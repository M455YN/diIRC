use base64::Engine;
use chrono::Local;
use futures::prelude::*;
use irc::client::prelude::*;
use irc::proto::message::Tag;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::fs::{self, File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt, SeekFrom};
use tokio::sync::Mutex;

mod ad_filter;
mod extensions;
mod handover;
mod ignore;
mod raw_log;
use ignore::ignore_matches;
use raw_log::{push_raw, RawLine};

#[derive(Serialize, Clone)]
struct IrcMessage {
    server_id: String,
    sender: String,
    content: String,
    channel: String,
    is_system: bool,
    timestamp: Option<String>,
    msgid: Option<String>,
    reply_to_msgid: Option<String>,
    reply_nick: Option<String>,
    reply_preview: Option<String>,
    /// Id of the matching line in the local log, so the frontend can tell it from its logged copy.
    log_id: Option<String>,
}

impl IrcMessage {
    fn system(server_id: String, sender: String, content: String, channel: String) -> Self {
        Self {
            server_id,
            sender,
            content,
            channel,
            is_system: true,
            timestamp: None,
            msgid: None,
            reply_to_msgid: None,
            reply_nick: None,
            reply_preview: None,
            log_id: None,
        }
    }
}

#[derive(Serialize, Clone)]
struct IrcUserEvent {
    server_id: String,
    channel: String,
    users: Vec<String>,
    event_type: String,
}

#[derive(Serialize, Clone)]
struct IrcStatusEvent {
    server_id: String,
    connected: bool,
    error: Option<String>,
}

#[derive(Serialize, Clone)]
struct IrcWelcomeNickEvent {
    server_id: String,
    welcome_nick: String,
}

#[derive(Serialize, Clone)]
struct IrcNickChangeEvent {
    server_id: String,
    old_nick: String,
    new_nick: String,
}

#[derive(Serialize, Clone)]
struct IrcListServerEvent {
    server_id: String,
}

#[derive(Serialize, Clone)]
struct IrcListItemEvent {
    server_id: String,
    channel: String,
    users: u32,
    topic: String,
}

#[derive(Serialize, Clone)]
struct IrcTopicEvent {
    server_id: String,
    channel: String,
    topic: String,
    set_by: Option<String>,
}

#[derive(Serialize, Clone)]
struct IrcOpsEvent {
    server_id: String,
    channel: String,
    ops: Vec<String>,
}

#[derive(Serialize, Clone)]
struct IrcModeEvent {
    server_id: String,
    channel: String,
    modes: String,
    set_by: Option<String>,
    is_full_listing: Option<bool>,
}

#[derive(Serialize, Clone)]
struct IrcTopicErrorEvent {
    server_id: String,
    channel: String,
    error: String,
}

#[derive(Serialize, Clone)]
struct IrcUserHostEvent {
    server_id: String,
    nick: String,
    host: String,
    realname: Option<String>,
}

fn emit_user_host(
    app: &AppHandle,
    server_id: &str,
    nick: &str,
    user: &str,
    host: &str,
    realname: Option<String>,
) {
    if nick.is_empty() || host.is_empty() {
        return;
    }
    let hostmask = if user.is_empty() {
        host.to_string()
    } else {
        format!("{}@{}", user, host)
    };
    let _ = app.emit(
        "irc_user_host_event",
        IrcUserHostEvent {
            server_id: server_id.to_string(),
            nick: nick.to_string(),
            host: hostmask,
            realname,
        },
    );
}

/// IRCv3 capabilities we ask for whenever a server advertises them (CAP LS / CAP NEW).
const WANTED_CAPS: &[&str] = &[
    "server-time",
    "away-notify",
    "batch",
    "echo-message",
    "message-tags",
    "draft/reply",
    "reply",
    "znc.in/server-time-iso",
    "znc.in/self-message",
    // Channel roster fidelity: full prefixes, host in NAMES, realname/account on JOIN,
    // and live updates for host / realname / account / invite changes.
    "multi-prefix",
    "userhost-in-names",
    "extended-join",
    "account-notify",
    "chghost",
    "setname",
    "invite-notify",
    // Message edit / delete (IRCv3 drafts).
    "draft/message-edit",
    "draft/message-redaction",
];

const NAMES_PREFIXES: &[char] = &['@', '+', '%', '~', '&', '!'];

fn is_channel_arg(arg: &str) -> bool {
    let arg = arg.trim();
    arg.starts_with('#') || arg.starts_with('&')
}

/// Channel name inside a 353 or 366. The nick and the `=`/`@`/`*` symbol are not
/// always at a fixed index, so pick the argument that is actually a channel.
fn names_reply_channel(args: &[String]) -> Option<String> {
    args.iter().find(|arg| is_channel_arg(arg)).cloned()
}

/// Every nick token in a 353. Names may be one trailing argument (`:nick nick`)
/// or one argument per nick when the server omits the trailing colon.
fn names_reply_tokens(args: &[String]) -> Vec<String> {
    let Some(channel_at) = args.iter().position(|arg| is_channel_arg(arg)) else {
        return Vec::new();
    };
    args.iter()
        .skip(channel_at + 1)
        .flat_map(|arg| arg.split_whitespace())
        .filter(|token| !token.is_empty() && *token != ":")
        .map(|token| token.trim_start_matches(':').to_string())
        .filter(|token| !token.is_empty())
        .collect()
}

/// Splits one 353 token (`@+nick` or, with userhost-in-names, `@+nick!user@host`)
/// into the leading status prefixes, the bare nick, and an optional (user, host).
fn parse_names_token(token: &str) -> (String, String, Option<(String, String)>) {
    let rest = token.trim_start_matches(NAMES_PREFIXES);
    let prefixes = token[..token.len() - rest.len()].to_string();
    match rest.split_once('!') {
        Some((nick, userhost)) => {
            let uh = userhost.split_once('@').map(|(u, h)| (u.to_string(), h.to_string()));
            (prefixes, nick.to_string(), uh)
        }
        None => (prefixes, rest.to_string(), None),
    }
}

fn irc_tag_value(tags: &Option<Vec<Tag>>, names: &[&str]) -> Option<String> {
    let tags = tags.as_ref()?;
    for Tag(key, value) in tags {
        let bare = key.strip_prefix('+').unwrap_or(key.as_str());
        if names
            .iter()
            .any(|name| bare.eq_ignore_ascii_case(name) || key.eq_ignore_ascii_case(name))
        {
            return value.clone();
        }
    }
    None
}

fn extract_reply_tags(tags: &Option<Vec<Tag>>) -> (Option<String>, Option<String>) {
    let msgid = irc_tag_value(tags, &["msgid"]);
    let reply_to = irc_tag_value(tags, &["draft/reply", "+draft/reply", "reply", "+reply"]);
    (msgid, reply_to)
}

/// Classic HexChat-style reply prefix in message body: `Nick: text`.
fn classic_reply_nick(content: &str) -> Option<String> {
    let trimmed = content.trim_start();
    let colon = trimmed.find(": ")?;
    let nick = trimmed[..colon].trim();
    if is_irc_nick(nick) {
        Some(nick.to_string())
    } else {
        None
    }
}

fn is_irc_nick(nick: &str) -> bool {
    !nick.is_empty()
        && nick.len() <= 64
        && nick
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-[]\\`_^{}|".contains(c))
}

/// Strip mIRC formatting codes (\x02 bold, \x03 color, \x0f reset, etc.).
fn strip_irc_codes(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            0x03 => {
                i += 1;
                // Optional foreground color digits
                let mut digits = 0;
                while digits < 2 && i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                    digits += 1;
                }
                if i < bytes.len() && bytes[i] == b',' {
                    i += 1;
                    let mut bg = 0;
                    while bg < 2 && i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                        bg += 1;
                    }
                }
            }
            0x02 | 0x0f | 0x16 | 0x1d | 0x1e | 0x1f => i += 1,
            _ => {
                let ch = text[i..].chars().next().unwrap();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

fn sanitize_reply_preview(preview: &str) -> String {
    strip_irc_codes(preview)
        .chars()
        .filter(|c| *c != '<' && *c != '>' && *c != '\n' && *c != '\r')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn reply_body_budget(nick: &str, channel: &str, tag_bytes: usize) -> usize {
    let user = nick;
    let host_fudge = 63usize;
    let overhead = 1 + nick.len() + 1 + user.len() + 1 + host_fudge + 1
        + "PRIVMSG".len()
        + 1
        + channel.len()
        + 2
        + 2;
    512usize.saturating_sub(overhead).saturating_sub(tag_bytes)
}

const COMPAT_QUOTE_MARK: &str = ": <";
const COMPAT_REPLY_SEP: &str = "> << ";
/// mIRC italic + grey (14) around the quoted preview for HexChat / legacy clients.
const COMPAT_QUOTE_STYLE_OPEN: &str = "\u{001d}\u{0003}14";
const COMPAT_QUOTE_STYLE_CLOSE: &str = "\u{000f}";

fn style_compat_preview(preview: &str) -> String {
    format!("{COMPAT_QUOTE_STYLE_OPEN}{preview}{COMPAT_QUOTE_STYLE_CLOSE}")
}

/// Legacy-visible reply on one IRC line: `nick: <styled-preview> << message`.
fn format_compat_reply(
    nick: Option<&str>,
    preview: Option<&str>,
    message: &str,
    max_bytes: usize,
) -> String {
    let Some(nick) = nick.map(str::trim).filter(|value| is_irc_nick(value)) else {
        return message.to_string();
    };
    if message.starts_with('/') || message.starts_with('\u{0001}') {
        return message.to_string();
    }

    let nick_prefix = format!("{nick}: ");
    if message
        .to_ascii_lowercase()
        .starts_with(&nick_prefix.to_ascii_lowercase())
    {
        return message.to_string();
    }

    let mut safe_preview = sanitize_reply_preview(preview.unwrap_or(""));
    while !safe_preview.is_empty() {
        let styled = style_compat_preview(&safe_preview);
        let candidate = format!("{nick_prefix}<{styled}{COMPAT_REPLY_SEP}{message}");
        if candidate.len() <= max_bytes {
            return candidate;
        }
        safe_preview.pop();
    }

    let nick_only = format!("{nick_prefix}{message}");
    if nick_only.len() <= max_bytes {
        nick_only
    } else {
        message.to_string()
    }
}

/// Inverse of `format_compat_reply`. Leaves classic `Nick: text` untouched.
fn strip_compat_reply(content: &str) -> (String, Option<String>, Option<String>) {
    let Some(colon) = content.find(COMPAT_QUOTE_MARK) else {
        return (content.to_string(), None, None);
    };
    let nick = content[..colon].trim();
    if !is_irc_nick(nick) {
        return (content.to_string(), None, None);
    }
    let after = &content[colon + COMPAT_QUOTE_MARK.len()..];
    let Some(end) = after.find(COMPAT_REPLY_SEP) else {
        return (content.to_string(), None, None);
    };
    let preview = strip_irc_codes(&after[..end]);
    if preview.contains('<') {
        return (content.to_string(), None, None);
    }
    (
        after[end + COMPAT_REPLY_SEP.len()..].to_string(),
        Some(nick.to_string()),
        Some(preview),
    )
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcSelfMsgidEvent {
    server_id: String,
    channel: String,
    local_id: String,
    msgid: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcCapsEvent {
    server_id: String,
    edit: bool,
    redact: bool,
}

/// Synthetic entry in `server_caps`: ISUPPORT `CLIENTTAGDENY` forbids relaying `+draft/edit`.
const EDIT_TAG_DENIED: &str = "x-isupport/clienttagdeny=draft/edit";
/// Same for `+typing`, which the server then would not relay.
const TYPING_TAG_DENIED: &str = "x-isupport/clienttagdeny=typing";
/// Same for the Luna handshake tag (`+lunairc/hello`).
const HELLO_TAG_DENIED: &str = "x-isupport/clienttagdeny=lunairc/hello";
/// Client tag that carries the Luna handshake to a channel without putting a line in anybody's chat.
const HELLO_TAG: &str = "+lunairc/hello";

/// Whether `CLIENTTAGDENY` (comma list, `*` = all, `-tag` = exempt) blocks the given client tag.
fn client_tag_denied(clienttagdeny: &str, tag: &str) -> bool {
    let mut denied = false;
    for entry in clienttagdeny.split(',').map(str::trim).filter(|e| !e.is_empty()) {
        if let Some(exempt) = entry.strip_prefix('-') {
            if exempt.eq_ignore_ascii_case(tag) {
                return false;
            }
        } else if entry == "*" || entry.eq_ignore_ascii_case(tag) {
            denied = true;
        }
    }
    denied
}

/// Message edit needs the `draft/message-edit` capability, client tags (`message-tags`), and a
/// server that does not strip `+draft/edit` via `CLIENTTAGDENY`. Redaction needs
/// `draft/message-redaction`. Nothing is assumed from `message-tags` alone.
fn message_caps_for(caps: Option<&HashSet<String>>) -> (bool, bool) {
    let Some(caps) = caps else {
        return (false, false);
    };
    let edit = caps.contains("draft/message-edit")
        && caps.contains("message-tags")
        && !caps.contains(EDIT_TAG_DENIED);
    let redact = caps.contains("draft/message-redaction");
    (edit, redact)
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcMessageEditEvent {
    server_id: String,
    channel: String,
    sender: String,
    /// msgid of the message being edited.
    msgid: String,
    content: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcMessageRedactEvent {
    server_id: String,
    channel: String,
    sender: String,
    msgid: String,
}

#[derive(Serialize, Clone)]
struct IrcBadChannelKeyEvent {
    server_id: String,
    channel: String,
    error: String,
}

#[derive(Serialize, Clone)]
struct IrcInviteOnlyEvent {
    server_id: String,
    channel: String,
    error: String,
}

#[derive(Serialize, Clone)]
struct IrcModeErrorEvent {
    server_id: String,
    channel: String,
    error: String,
}

#[derive(Serialize, Clone)]
struct IrcInvitedEvent {
    server_id: String,
    channel: String,
    inviter: String,
}

#[derive(Serialize, Clone)]
struct IrcMotdEvent {
    server_id: String,
    motd: Vec<String>,
}

#[derive(Serialize, Clone)]
struct IrcAwayEvent {
    server_id: String,
    nick: String,
    away: bool,
    reason: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Default)]
struct LogLineMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    m: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    r: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rn: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ro: Option<u64>,
    /// Message was edited after it was first sent.
    #[serde(skip_serializing_if = "Option::is_none")]
    e: Option<bool>,
    /// Unique local id of this log line; lets live messages and logged copies be matched exactly.
    #[serde(skip_serializing_if = "Option::is_none")]
    i: Option<String>,
    /// Write blank padding after the meta so the server `msgid` can later be patched in place
    /// without changing the line length (log offsets are byte positions).
    #[serde(skip)]
    reserve_msgid: bool,
}

impl LogLineMeta {
    fn is_empty(&self) -> bool {
        self.e.is_none()
            && self.m.is_none()
            && self.r.is_none()
            && self.rn.is_none()
            && self.rp.is_none()
            && self.ro.is_none()
            && self.i.is_none()
            && !self.reserve_msgid
    }
}

fn inbound_log_meta(
    msgid: &Option<String>,
    reply_to_msgid: &Option<String>,
    content: &str,
    reply_nick: &Option<String>,
    reply_preview: &Option<String>,
) -> Option<LogLineMeta> {
    let meta = LogLineMeta {
        m: msgid.clone(),
        r: reply_to_msgid.clone(),
        rn: reply_nick.clone().or_else(|| classic_reply_nick(content)),
        rp: reply_preview.clone(),
        ro: None,
        e: None,
        i: None,
        reserve_msgid: false,
    };
    if meta.is_empty() {
        None
    } else {
        Some(meta)
    }
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LogEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    timestamp: String,
    sender: String,
    content: String,
    #[serde(default)]
    offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    msgid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_to_msgid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_nick: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_preview: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reply_parent_offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    edited: Option<bool>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct LogPage {
    entries: Vec<LogEntry>,
    next_offset: Option<u64>,
    #[serde(default)]
    next_after: Option<u64>,
}

/// Structured search criteria produced by the frontend query parser
/// (`src/lib/search/search-query.ts`). All text matching is case-insensitive.
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
struct SearchCriteria {
    /// Every term must appear in the lowercased content (`foo bar`).
    #[serde(default)]
    terms: Vec<String>,
    /// Exact multi-word phrases that must appear verbatim (`"quoted phrase"`).
    #[serde(default)]
    phrases: Vec<String>,
    /// Terms that must NOT appear in the content (`-term`).
    #[serde(default)]
    exclude_terms: Vec<String>,
    /// Exact phrases that must NOT appear (`-"quoted phrase"`).
    #[serde(default)]
    exclude_phrases: Vec<String>,
    /// `from:` — resolved by the frontend into a list of nicks (nick OR realname
    /// match against the member list). Case-insensitive ANY-of match.
    #[serde(default)]
    senders: Vec<String>,
    /// `mentions:` — case-insensitive substring match in content.
    #[serde(default)]
    mention: Option<String>,
    /// Inclusive lower bound, local time formatted `YYYY-MM-DD HH:MM:SS`.
    #[serde(default)]
    after: Option<String>,
    /// Inclusive upper bound, local time formatted `YYYY-MM-DD HH:MM:SS`.
    #[serde(default)]
    before: Option<String>,
    /// `/pattern/` regex literals the content must match (patterns carry inline `(?i)`).
    #[serde(default)]
    regexes: Vec<String>,
    /// Negated regex literals (`-/pattern/`).
    #[serde(default)]
    exclude_regexes: Vec<String>,
    /// Maximum number of hits returned per page (default 200).
    #[serde(default)]
    limit: Option<usize>,
    /// Sort order: "newest" (default) or "oldest".
    #[serde(default)]
    order: Option<String>,
    /// For pagination / lazy loading when order == "newest": only matches with offset < before_offset.
    #[serde(default)]
    before_offset: Option<u64>,
    /// For pagination / lazy loading when order == "oldest": only matches with offset > after_offset.
    #[serde(default)]
    after_offset: Option<u64>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SearchHit {
    timestamp: String,
    sender: String,
    content: String,
    offset: u64,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ChannelConfig {
    name: String,
    password: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct IrcConnectParams {
    server_id: String,
    host: String,
    port: u16,
    nicknames: Vec<String>,
    #[serde(default)]
    username: Option<String>,
    #[serde(default)]
    realname: Option<String>,
    #[serde(default)]
    password: Option<String>,
    #[serde(default)]
    channels: Vec<ChannelConfig>,
    #[serde(default)]
    use_tls: bool,
    #[serde(default)]
    parse_legacy_znc_timestamps: bool,
    /// Lines run right after registration, before the channels are joined (see `parse_startup_line`).
    #[serde(default)]
    on_connect_commands: Vec<String>,
}

/// One step of the on-connect command list.
#[derive(Debug, PartialEq)]
enum StartupStep {
    Wait(std::time::Duration),
    /// Command and parameters of a raw IRC line; the last parameter is the trailing one.
    Send(String, Vec<String>),
}

const STARTUP_MAX_WAIT_SECS: u64 = 30;

/// Translates one user-written line (`/msg NickServ identify x`, `/wait 2`, `MODE me +x`, ...) into a step.
/// Blank lines and `;` comments yield `None`.
fn parse_startup_line(line: &str) -> Option<StartupStep> {
    let line = line.trim().trim_start_matches('/').trim();
    if line.is_empty() || line.starts_with(';') {
        return None;
    }
    let (cmd, rest) = match line.split_once(char::is_whitespace) {
        Some((cmd, rest)) => (cmd, rest.trim()),
        None => (line, ""),
    };
    let lower = cmd.to_ascii_lowercase();
    let service = |name: &str| {
        Some(StartupStep::Send(
            "PRIVMSG".to_string(),
            vec![name.to_string(), rest.to_string()],
        ))
    };
    match lower.as_str() {
        "wait" | "sleep" => {
            let secs: f64 = rest.parse().ok()?;
            let secs = secs.clamp(0.0, STARTUP_MAX_WAIT_SECS as f64);
            Some(StartupStep::Wait(std::time::Duration::from_millis((secs * 1000.0) as u64)))
        }
        "ns" | "nickserv" => service("NickServ"),
        "cs" | "chanserv" => service("ChanServ"),
        "hs" | "hostserv" => service("HostServ"),
        "bs" | "botserv" => service("BotServ"),
        "ms" | "memoserv" => service("MemoServ"),
        "msg" | "privmsg" | "notice" => {
            let (target, text) = rest.split_once(char::is_whitespace)?;
            let verb = if lower == "notice" { "NOTICE" } else { "PRIVMSG" };
            Some(StartupStep::Send(
                verb.to_string(),
                vec![target.to_string(), text.trim().to_string()],
            ))
        }
        "raw" | "quote" => parse_raw_irc_line(rest),
        _ => parse_raw_irc_line(line),
    }
}

/// Splits `CMD a b :trailing text` into the command and its parameters.
fn parse_raw_irc_line(line: &str) -> Option<StartupStep> {
    let line = line.trim();
    let (head, trailing) = match line.split_once(" :") {
        Some((head, trailing)) => (head, Some(trailing)),
        None => (line, None),
    };
    let mut words = head.split_whitespace();
    let cmd = words.next()?.to_ascii_uppercase();
    let mut params: Vec<String> = words.map(str::to_string).collect();
    if let Some(trailing) = trailing {
        params.push(trailing.to_string());
    }
    Some(StartupStep::Send(cmd, params))
}

struct RecentSentMessage {
    server_id: String,
    target: String,
    content: String,
    timestamp: std::time::Instant,
    local_id: Option<String>,
}

struct IrcState {
    senders: Arc<Mutex<HashMap<String, Sender>>>,
    nicknames: Arc<Mutex<HashMap<String, String>>>,
    /// Key: "server_id\x00channel_lowercase" → set of lowercase nicks
    channel_members: Arc<Mutex<HashMap<String, HashSet<String>>>>,
    recent_sent_messages: Arc<Mutex<Vec<RecentSentMessage>>>,
    /// IRCv3 capabilities acknowledged per server_id
    server_caps: Arc<Mutex<HashMap<String, HashSet<String>>>>,
    /// Ignore masks (`nick`, `nick!user@host`, `user@host`; `*` and `?` wildcards), set by the frontend.
    ignore_list: Arc<Mutex<Vec<String>>>,
    /// QUIT message sent when we disconnect; empty means the default.
    quit_message: Arc<Mutex<String>>,
    /// Last lines of IRC traffic per server, for the raw log viewer.
    raw_log: Arc<Mutex<HashMap<String, std::collections::VecDeque<RawLine>>>>,
}

/// The raw IRC lines kept for a server (newest last).
#[tauri::command]
async fn get_raw_log(state: State<'_, IrcState>, server_id: String) -> Result<Vec<RawLine>, String> {
    Ok(state
        .raw_log
        .lock()
        .await
        .get(&server_id)
        .map(|queue| queue.iter().cloned().collect())
        .unwrap_or_default())
}

#[tauri::command]
async fn clear_raw_log(state: State<'_, IrcState>, server_id: String) -> Result<(), String> {
    state.raw_log.lock().await.remove(&server_id);
    Ok(())
}

/// Luna-to-Luna emoji reaction carried in a CTCP: `\x01LUNAREACT <+|-><emoji> <author> <hash> [#channel]\x01`.
/// It is only ever sent privately to individual Luna users, never to a channel, so nothing shows up in
/// anybody else's chat. The channel is named inside when the reaction belongs to a channel message.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcReactionEvent {
    server_id: String,
    /// Channel, or the peer's nick for private messages (the same key the log uses).
    target: String,
    sender: String,
    author: String,
    hash: String,
    emoji: String,
    add: bool,
}

/// Everything the server said about one nick in answer to a WHOIS, as (key, value) pairs the frontend labels.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcWhoisEvent {
    server_id: String,
    nick: String,
    entries: Vec<(String, String)>,
}

/// Luna-to-Luna CTCP (`\x01LUNAAVATAR <body>\x01`, `\x01LUNA HELLO <body>\x01`), forwarded as-is for the
/// frontend to interpret: it decides whether the experimental feature is on for this server.
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcLunaCtcpEvent {
    server_id: String,
    sender: String,
    /// Where it was addressed: a channel (announcement) or our own nick (request / reply).
    target: String,
    /// True for a NOTICE (reply), false for a PRIVMSG (announcement or request).
    notice: bool,
    body: String,
}

/// Someone started or stopped typing (IRCv3 `+typing` client tag on a TAGMSG).
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct IrcTypingEvent {
    server_id: String,
    /// Channel, or the peer's nick for private messages.
    target: String,
    sender: String,
    /// `active`, `paused` or `done`.
    state: String,
}

/// Tells a channel or user that we are typing (`@+typing=<state> TAGMSG <target>`). A server that does
/// not relay client tags is skipped silently: there is nobody to show it to.
#[tauri::command]
async fn send_typing(
    state: State<'_, IrcState>,
    server_id: String,
    target: String,
    typing_state: String,
) -> Result<(), String> {
    if !matches!(typing_state.as_str(), "active" | "paused" | "done") || target.contains(char::is_whitespace) {
        return Err("Invalid typing notification".to_string());
    }
    let supported = state.server_caps.lock().await.get(&server_id).is_some_and(|caps| {
        caps.contains("message-tags") && !caps.contains(TYPING_TAG_DENIED)
    });
    if !supported {
        return Ok(());
    }
    let senders = state.senders.lock().await;
    let sender = senders
        .get(&server_id)
        .ok_or_else(|| format!("Not connected to server {server_id}"))?;
    let typing_state_for_log = typing_state.clone();
    let tagged = Message::with_tags(
        Some(vec![Tag("+typing".to_string(), Some(typing_state))]),
        None,
        "TAGMSG",
        vec![&target],
    )
    .map_err(|e| format!("Failed to build typing notification: {e}"))?;
    let result = sender.send(tagged).map_err(|e| e.to_string());
    drop(senders);
    push_raw(&state.raw_log, &server_id, "tx", &format!("@+typing={} TAGMSG {}", typing_state_for_log, target)).await;
    result
}

/// Parses the part after `LUNAREACT ` into (add, emoji, author, hash, channel).
fn parse_reaction(body: &str) -> Option<(bool, String, String, String, Option<String>)> {
    let mut parts = body.split_whitespace();
    let action = parts.next()?;
    let (add, emoji) = match action.chars().next()? {
        '+' => (true, &action[1..]),
        '-' => (false, &action[1..]),
        _ => return None,
    };
    let author = parts.next()?;
    let hash = parts.next()?;
    let channel = parts.next().map(str::to_string);
    if emoji.is_empty() || parts.next().is_some() {
        return None;
    }
    if channel.as_deref().is_some_and(|c| !is_channel_arg(c)) {
        return None;
    }
    Some((add, emoji.to_string(), author.to_string(), hash.to_string(), channel))
}

/// Sends a CTCP (`\x01body\x01`) as PRIVMSG, or as NOTICE for replies, without logging it.
#[tauri::command]
async fn send_ctcp(
    state: State<'_, IrcState>,
    server_id: String,
    target: String,
    body: String,
    notice: Option<bool>,
) -> Result<(), String> {
    if target.contains(char::is_whitespace) || body.contains(['\r', '\n', '\u{1}']) {
        return Err("Invalid CTCP".to_string());
    }
    // Luna CTCPs go to one user at a time. In a channel everybody (other clients, older Lunas) would see them.
    if is_channel_arg(&target) || target.starts_with(['+', '!']) {
        return Err("Luna CTCPs are never sent to a channel".to_string());
    }
    let senders = state.senders.lock().await;
    let sender = senders
        .get(&server_id)
        .ok_or_else(|| format!("Not connected to server {server_id}"))?;
    let text = format!("\u{1}{body}\u{1}");
    let target_for_log = target.clone();
    let command = if notice.unwrap_or(false) {
        Command::NOTICE(target, text)
    } else {
        Command::PRIVMSG(target, text)
    };
    let result = sender.send(command).map_err(|e| e.to_string());
    drop(senders);
    push_raw(&state.raw_log, &server_id, "tx", &format!("CTCP {} {}", target_for_log, body)).await;
    result
}

/// Announces Luna to a channel as a client tag on a TAGMSG (`@+lunairc/hello=<version>:<features> TAGMSG #chan`).
/// A TAGMSG is not a chat line: clients without message-tags never get it and the others do not show it.
/// Returns false when the server cannot relay it, so the caller can greet individual users instead.
#[tauri::command]
async fn send_luna_hello(
    state: State<'_, IrcState>,
    server_id: String,
    target: String,
    value: String,
) -> Result<bool, String> {
    if !is_channel_arg(&target)
        || target.contains(char::is_whitespace)
        || value.is_empty()
        || !value.chars().all(|c| c.is_ascii_alphanumeric() || ".+-,:".contains(c))
    {
        return Err("Invalid Luna hello".to_string());
    }
    let supported = state.server_caps.lock().await.get(&server_id).is_some_and(|caps| {
        caps.contains("message-tags") && !caps.contains(HELLO_TAG_DENIED)
    });
    if !supported {
        return Ok(false);
    }
    let senders = state.senders.lock().await;
    let sender = senders
        .get(&server_id)
        .ok_or_else(|| format!("Not connected to server {server_id}"))?;
    let tagged = Message::with_tags(
        Some(vec![Tag(HELLO_TAG.to_string(), Some(value.clone()))]),
        None,
        "TAGMSG",
        vec![&target],
    )
    .map_err(|e| format!("Failed to build Luna hello: {e}"))?;
    let result = sender.send(tagged).map_err(|e| e.to_string());
    drop(senders);
    push_raw(&state.raw_log, &server_id, "tx", &format!("@{}={} TAGMSG {}", HELLO_TAG, value, target)).await;
    result.map(|_| true)
}

/// Asks the server about one nick; the answer arrives as an `irc_whois` event.
#[tauri::command]
async fn send_whois(state: State<'_, IrcState>, server_id: String, nick: String) -> Result<(), String> {
    if nick.is_empty() || nick.contains([' ', ',', '\r', '\n']) {
        return Err("Invalid nick".to_string());
    }
    let senders = state.senders.lock().await;
    let sender = senders
        .get(&server_id)
        .ok_or_else(|| format!("Not connected to server {server_id}"))?;
    sender.send(Command::Raw("WHOIS".to_string(), vec![nick])).map_err(|e| e.to_string())
}

/// Sets the QUIT message used when disconnecting (kept short: IRC servers truncate long ones).
#[tauri::command]
async fn set_quit_message(state: State<'_, IrcState>, message: String) -> Result<(), String> {
    *state.quit_message.lock().await = message.replace(['\r', '\n'], " ").chars().take(160).collect();
    Ok(())
}

/// Replaces the list of ignored users; their notices, CTCP and typing are dropped (chat messages are hidden by the frontend).
#[tauri::command]
async fn set_ignore_list(state: State<'_, IrcState>, patterns: Vec<String>) -> Result<(), String> {
    *state.ignore_list.lock().await = patterns
        .into_iter()
        .map(|mask| mask.trim().to_string())
        .filter(|mask| !mask.is_empty())
        .collect();
    Ok(())
}

#[derive(Clone)]
struct LogState {
    writers: Arc<Mutex<HashMap<String, Arc<Mutex<File>>>>>,
}

fn safe_log_component(value: &str) -> String {
    let sanitized: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.' | '#') {
                character
            } else {
                '_'
            }
        })
        .collect();

    let sanitized = sanitized.trim_matches('.');
    if sanitized.is_empty() || sanitized == ".." {
        "unknown".to_string()
    } else {
        sanitized.to_string()
    }
}

fn log_path(app: &AppHandle, server_id: &str, target: &str) -> Result<(String, PathBuf), String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Failed to resolve application data directory: {error}"))?
        .join("logs");
    let safe_server = safe_log_component(server_id);
    let safe_target = safe_log_component(target);
    // Windows and macOS file systems ignore case, so `#Foo` and `#foo` must share one writer.
    let key = if cfg!(any(windows, target_os = "macos")) {
        format!("{server_id}\0{target}").to_lowercase()
    } else {
        format!("{server_id}\0{target}")
    };
    Ok((
        key,
        root.join(safe_server).join(format!("{safe_target}.log")),
    ))
}

fn extract_message_timestamp(
    tags: &Option<Vec<irc::proto::message::Tag>>,
    content: &mut String,
    parse_legacy: bool,
) -> Option<String> {
    if let Some(tags_vec) = tags {
        for tag in tags_vec {
            if tag.0 == "time" || tag.0 == "znc.in/server-time-iso" {
                if let Some(ref val) = tag.1 {
                    if !val.trim().is_empty() {
                        return Some(val.trim().to_string());
                    }
                }
            }
        }
    }

    if parse_legacy {
        use regex::Regex;
        static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
        let re = RE.get_or_init(|| Regex::new(r"^\[(\d{2}:\d{2}(?::\d{2})?)\]\s*").unwrap());

        let matched = re.captures(content).and_then(|captures| {
            let time_str = captures.get(1)?.as_str().to_string();
            let match_len = captures.get(0)?.len();
            Some((time_str, match_len))
        });

        if let Some((time_str, match_len)) = matched {
            *content = content[match_len..].to_string();
            let today = chrono::Local::now().format("%Y-%m-%d").to_string();
            let naive_str = if time_str.len() == 5 {
                format!("{today} {time_str}:00")
            } else {
                format!("{today} {time_str}")
            };
            // Legacy ZNC prefixes are the bouncer's local wall-clock time, not UTC.
            if let Some(local) = chrono::NaiveDateTime::parse_from_str(&naive_str, "%Y-%m-%d %H:%M:%S")
                .ok()
                .and_then(|naive| naive.and_local_timezone(chrono::Local).earliest())
            {
                return Some(local.to_rfc3339());
            }
        }
    }

    None
}

/// Unique id for a log line: wall-clock nanoseconds plus a process-wide counter.
fn new_log_line_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default();
    format!("{:x}-{:x}", nanos, COUNTER.fetch_add(1, Ordering::Relaxed))
}

async fn append_log_line(
    app: &AppHandle,
    state: &LogState,
    server_id: &str,
    target: &str,
    sender: &str,
    content: &str,
    meta: Option<LogLineMeta>,
) -> Result<String, String> {
    append_log_line_at(app, state, server_id, target, sender, content, meta, None).await
}

/// Formats an IRCv3 `time` tag (RFC 3339) as a local `YYYY-MM-DD HH:MM:SS` log timestamp.
fn format_log_timestamp(server_time: Option<&str>) -> String {
    server_time
        .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
        .map(|parsed| parsed.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| Local::now().format("%Y-%m-%d %H:%M:%S").to_string())
}

async fn append_log_line_at(
    app: &AppHandle,
    state: &LogState,
    server_id: &str,
    target: &str,
    sender: &str,
    content: &str,
    meta: Option<LogLineMeta>,
    server_time: Option<&str>,
) -> Result<String, String> {
    if target == "***" || sender == "***" || target.trim().is_empty() {
        return Ok(String::new());
    }
    let (key, path) = log_path(app, server_id, target)?;
    let writer = {
        let mut writers = state.writers.lock().await;
        if let Some(writer) = writers.get(&key) {
            writer.clone()
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)
                    .await
                    .map_err(|error| format!("Failed to create log directory: {error}"))?;
            }
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .await
                .map_err(|error| format!("Failed to open log file: {error}"))?;
            let writer = Arc::new(Mutex::new(file));
            writers.insert(key, writer.clone());
            writer
        }
    };

    let timestamp = format_log_timestamp(server_time);
    let normalized_content = content.replace(['\r', '\n'], " ");
    let mut meta = meta.unwrap_or_default();
    let line_id = meta.i.clone().unwrap_or_else(new_log_line_id);
    meta.i = Some(line_id.clone());
    let padding = if meta.reserve_msgid { " ".repeat(MSGID_PATCH_RESERVE) } else { String::new() };
    let meta_suffix = serde_json::to_string(&meta)
        .map(|json| format!("\u{001e}{json}{padding}"))
        .unwrap_or_default();
    let line = format!("[{timestamp}] <{sender}> {normalized_content}{meta_suffix}\n");
    let mut file = writer.lock().await;
    file.write_all(line.as_bytes())
        .await
        .map_err(|error| format!("Failed to append log line: {error}"))?;
    file.flush()
        .await
        .map_err(|error| format!("Failed to flush log line: {error}"))?;
    Ok(line_id)
}

/// Blank bytes reserved after the meta of our own messages for the server `msgid` (see `reserve_msgid`).
const MSGID_PATCH_RESERVE: usize = 96;

/// Stores the server `msgid` on our own logged message (found by its local id) without changing
/// the line length, so byte offsets used as message ids and cursors stay valid. Only the log tail
/// is searched. shortcut: needs the reserved padding to fit, otherwise the msgid is not persisted.
async fn patch_log_msgid(
    app: &AppHandle,
    state: &LogState,
    server_id: &str,
    target: &str,
    local_id: &str,
    msgid: &str,
) -> Result<bool, String> {
    const TAIL_BYTES: u64 = 256 * 1024;
    let (key, path) = log_path(app, server_id, target)?;
    if !path.exists() {
        return Ok(false);
    }
    let needle = format!("\"i\":\"{}\"", local_id.replace('\\', "\\\\").replace('"', "\\\"")).into_bytes();
    // Hold the append handle so no write interleaves with the in-place patch.
    let writer = state.writers.lock().await.get(&key).cloned();
    let _guard = match writer.as_ref() {
        Some(w) => Some(w.lock().await),
        None => None,
    };
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
        .await
        .map_err(|e| format!("Failed to open log file: {e}"))?;
    let len = file.metadata().await.map_err(|e| e.to_string())?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).await.map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity((len - start) as usize);
    file.read_to_end(&mut buf).await.map_err(|e| e.to_string())?;

    let Some(pos) = buf.windows(needle.len()).rposition(|w| w == needle.as_slice()) else {
        return Ok(false);
    };
    let line_start = match buf[..pos].iter().rposition(|b| *b == b'\n') {
        Some(i) => i + 1,
        None if start == 0 => 0,
        None => return Ok(false),
    };
    let line_end = buf[pos..].iter().position(|b| *b == b'\n').map_or(buf.len(), |i| pos + i);
    let line = &buf[line_start..line_end];
    let Some(rs) = line.iter().position(|b| *b == 0x1e) else {
        return Ok(false);
    };
    let raw_meta = &line[rs + 1..];
    let Ok(mut meta) = serde_json::from_slice::<LogLineMeta>(raw_meta) else {
        return Ok(false);
    };
    if meta.m.is_some() {
        return Ok(false);
    }
    meta.m = Some(msgid.to_string());
    let Ok(mut json) = serde_json::to_vec(&meta) else {
        return Ok(false);
    };
    if json.len() > raw_meta.len() {
        return Ok(false);
    }
    json.resize(raw_meta.len(), b' ');
    file.seek(SeekFrom::Start(start + (line_start + rs + 1) as u64))
        .await
        .map_err(|e| e.to_string())?;
    file.write_all(&json).await.map_err(|e| e.to_string())?;
    file.flush().await.map_err(|e| e.to_string())?;
    Ok(true)
}

/// Writes a "System" line (join, mode change, ...) to the channel log without showing it anywhere.
async fn log_system_line(app: &AppHandle, state: &LogState, server_id: &str, target: &str, content: &str) {
    let _ = append_log_line(app, state, server_id, target, "System", content, None).await;
}

async fn emit_and_log_system_message(
    app: &AppHandle,
    log_state: &LogState,
    server_id: &str,
    target_channel: &str,
    content: &str,
) {
    if !target_channel.trim().is_empty() && (target_channel.starts_with('#') || target_channel.starts_with('&')) {
        log_system_line(app, log_state, server_id, target_channel, content).await;
    }
    let msg_payload = IrcMessage::system(
        server_id.to_string(),
        "System".to_string(),
        content.to_string(),
        target_channel.to_string(),
    );
    let _ = app.emit("irc_message", msg_payload);
}

async fn close_server_logs(state: &LogState, server_id: &str) {
    let prefix = format!("{server_id}\0");
    state
        .writers
        .lock()
        .await
        .retain(|key, _| !key.starts_with(&prefix));
}

fn parse_log_line(line: &str) -> Option<LogEntry> {
    let timestamp_end = line.find("] <")?;
    let timestamp = line.get(1..timestamp_end)?.to_string();
    let sender_start = timestamp_end + 3;
    let sender_end = line.get(sender_start..)?.find("> ")? + sender_start;
    let sender = line.get(sender_start..sender_end)?.to_string();
    let raw_content = line.get(sender_end + 2..)?.to_string();

    let mut msgid = None;
    let mut reply_to_msgid = None;
    let mut reply_nick = None;
    let mut reply_preview = None;
    let mut reply_parent_offset = None;
    let mut edited = None;
    let mut id = None;

    let content = if let Some((body, meta_json)) = raw_content.split_once('\u{001e}') {
        if let Ok(meta) = serde_json::from_str::<LogLineMeta>(meta_json) {
            msgid = meta.m;
            reply_to_msgid = meta.r;
            reply_nick = meta.rn;
            reply_preview = meta.rp;
            reply_parent_offset = meta.ro;
            edited = meta.e;
            id = meta.i;
        }
        body.to_string()
    } else {
        raw_content
    };

    Some(LogEntry {
        id,
        timestamp,
        sender,
        content,
        offset: 0,
        msgid,
        reply_to_msgid,
        reply_nick,
        reply_preview,
        reply_parent_offset,
        edited,
    })
}

/// Stops appends to a log and waits for one in flight; the returned guard keeps new appends out
/// until the caller has rewritten the file.
async fn lock_log_for_rewrite<'a>(
    state: &'a LogState,
    key: &str,
) -> tokio::sync::MutexGuard<'a, HashMap<String, Arc<Mutex<File>>>> {
    let mut writers = state.writers.lock().await;
    if let Some(writer) = writers.remove(key) {
        // shortcut: an append that already cloned the handle may still land in the old file; rare, upgrade by moving to a single writer task.
        drop(writer.lock().await);
    }
    writers
}

/// Replaces a log through a temporary file, so a crash or a full disk cannot leave it half written.
async fn write_log_atomic(path: &std::path::Path, content: &str) -> Result<(), String> {
    let tmp = path.with_extension("log.tmp");
    fs::write(&tmp, content).await.map_err(|e| format!("Failed to write updated log file: {e}"))?;
    if let Err(e) = fs::rename(&tmp, path).await {
        let _ = fs::remove_file(&tmp).await;
        return Err(format!("Failed to replace log file: {e}"));
    }
    Ok(())
}

async fn remove_last_log_line_internal(
    app: &AppHandle,
    state: &LogState,
    server_id: &str,
    target: &str,
    sender: &str,
) -> Result<bool, String> {
    let (key, path) = log_path(app, server_id, target)?;
    let _writers = lock_log_for_rewrite(state, &key).await;

    if !path.exists() {
        return Ok(false);
    }

    let content = match fs::read_to_string(&path).await {
        Ok(c) => c,
        Err(e) => return Err(format!("Failed to read log file: {e}")),
    };

    let mut lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        let _ = fs::remove_file(&path).await;
        return Ok(false);
    }

    let mut remove_idx = None;
    for (i, line) in lines.iter().enumerate().rev() {
        if let Some(entry) = parse_log_line(line) {
            if entry.sender.eq_ignore_ascii_case(sender) || sender.is_empty() || sender == "You" {
                remove_idx = Some(i);
                break;
            }
        }
    }

    if let Some(idx) = remove_idx {
        lines.remove(idx);
        if lines.is_empty() {
            if let Err(e) = fs::remove_file(&path).await {
                log::error!("Failed to remove empty log file {:?}: {}", path, e);
            }
        } else {
            write_log_atomic(&path, &(lines.join("\n") + "\n")).await?;
        }
        Ok(true)
    } else {
        Ok(false)
    }
}

/// Rebuilds a log line with new body text and the "edited" flag, keeping its header and meta.
fn rewrite_log_line_content(line: &str, new_content: &str) -> Option<String> {
    let timestamp_end = line.find("] <")?;
    let sender_start = timestamp_end + 3;
    let sender_end = line.get(sender_start..)?.find("> ")? + sender_start;
    let header = line.get(..sender_end + 2)?;
    let raw = line.get(sender_end + 2..)?;
    let mut meta = match raw.split_once('\u{001e}') {
        Some((_, json)) => serde_json::from_str::<LogLineMeta>(json).unwrap_or_default(),
        None => LogLineMeta::default(),
    };
    meta.e = Some(true);
    let json = serde_json::to_string(&meta).ok()?;
    let body = new_content.replace(['\r', '\n'], " ");
    Some(format!("{header}{body}\u{001e}{json}"))
}

/// Edits (`Some(content)`) or removes (`None`) the logged message with the given msgid.
/// With `sender` set, only a line written by that nick is touched. Returns whether a line changed.
async fn rewrite_log_message(
    app: &AppHandle,
    state: &LogState,
    server_id: &str,
    target: &str,
    msgid: &str,
    sender: Option<&str>,
    new_content: Option<&str>,
) -> Result<bool, String> {
    let (key, path) = log_path(app, server_id, target)?;
    let _writers = lock_log_for_rewrite(state, &key).await;
    if !path.exists() {
        return Ok(false);
    }
    let needle = format!("\"m\":\"{}\"", msgid.replace('\\', "\\\\").replace('"', "\\\""));

    let content = fs::read_to_string(&path)
        .await
        .map_err(|e| format!("Failed to read log file: {e}"))?;
    let mut lines: Vec<String> = content.lines().map(str::to_string).collect();

    let idx = lines.iter().rposition(|line| {
        line.contains(&needle)
            && parse_log_line(line).is_some_and(|entry| {
                entry.msgid.as_deref() == Some(msgid)
                    && sender.map_or(true, |nick| entry.sender.eq_ignore_ascii_case(nick))
            })
    });
    let Some(idx) = idx else {
        return Ok(false);
    };

    match new_content {
        Some(text) => match rewrite_log_line_content(&lines[idx], text) {
            Some(updated) => lines[idx] = updated,
            None => return Ok(false),
        },
        None => {
            lines.remove(idx);
        }
    }

    if lines.is_empty() {
        let _ = fs::remove_file(&path).await;
    } else {
        write_log_atomic(&path, &(lines.join("\n") + "\n")).await?;
    }
    Ok(true)
}

/// Log file a message belongs to: the channel itself, or the peer nick for private messages.
fn log_target_for(channel: &str, sender: &str, is_self_sender: bool) -> String {
    if channel.starts_with('#') || channel.starts_with('&') || is_self_sender {
        channel.to_string()
    } else {
        sender.to_string()
    }
}

/// Applies ISUPPORT (005) tokens that affect message editing and re-emits the flags.
async fn apply_isupport(
    app: &AppHandle,
    server_caps: &Arc<Mutex<HashMap<String, HashSet<String>>>>,
    server_id: &str,
    args: &[String],
) {
    let deny = args.iter().find_map(|token| {
        token
            .split_once('=')
            .filter(|(key, _)| key.eq_ignore_ascii_case("CLIENTTAGDENY"))
            .map(|(_, value)| value.to_string())
    });
    let Some(deny) = deny else {
        return;
    };
    let mut map = server_caps.lock().await;
    let entry = map.entry(server_id.to_string()).or_default();
    if client_tag_denied(&deny, "draft/edit") {
        entry.insert(EDIT_TAG_DENIED.to_string());
    } else {
        entry.remove(EDIT_TAG_DENIED);
    }
    if client_tag_denied(&deny, "typing") {
        entry.insert(TYPING_TAG_DENIED.to_string());
    } else {
        entry.remove(TYPING_TAG_DENIED);
    }
    if client_tag_denied(&deny, "lunairc/hello") {
        entry.insert(HELLO_TAG_DENIED.to_string());
    } else {
        entry.remove(HELLO_TAG_DENIED);
    }
    let (edit, redact) = message_caps_for(Some(&*entry));
    drop(map);
    let _ = app.emit(
        "irc_caps",
        IrcCapsEvent {
            server_id: server_id.to_string(),
            edit,
            redact,
        },
    );
}

async fn read_log_tail(
    app: &AppHandle,
    server_id: &str,
    target: &str,
) -> Result<Vec<LogEntry>, String> {
    Ok(read_log_page(app, server_id, target, None).await?.entries)
}

async fn read_log_page(
    app: &AppHandle,
    server_id: &str,
    target: &str,
    before: Option<u64>,
) -> Result<LogPage, String> {
    let (_, path) = log_path(app, server_id, target)?;
    let mut file = match File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LogPage {
                entries: Vec::new(),
                next_offset: None,
                next_after: None,
            })
        }
        Err(error) => return Err(format!("Failed to open log file: {error}")),
    };

    let file_size = file
        .metadata()
        .await
        .map_err(|error| format!("Failed to read log metadata: {error}"))?
        .len();
    let mut position = before.unwrap_or(file_size).min(file_size);
    if position == 0 {
        return Ok(LogPage {
            entries: Vec::new(),
            next_offset: None,
            next_after: None,
        });
    }

    let end = position;
    let mut page = Vec::new();
    const CHUNK_SIZE: u64 = 16384;

    while position > 0 {
        let read_size = position.min(CHUNK_SIZE);
        position -= read_size;
        file.seek(SeekFrom::Start(position))
            .await
            .map_err(|error| format!("Failed to seek log file: {error}"))?;
        let mut chunk = vec![0; read_size as usize];
        file.read_exact(&mut chunk)
            .await
            .map_err(|error| format!("Failed to read log file: {error}"))?;
        chunk.extend_from_slice(&page);
        page = chunk;

        if page.iter().filter(|byte| **byte == b'\n').count() > 200 || position == 0 {
            break;
        }
    }

    let content_start = if position > 0 {
        page.iter()
            .position(|byte| *byte == b'\n')
            .map(|index| index + 1)
            .unwrap_or(page.len())
    } else {
        0
    };
    let content = &page[content_start..];
    let mut lines = Vec::new();
    let mut line_offset = end - page.len() as u64 + content_start as u64;

    for line in content.split(|byte| *byte == b'\n') {
        let current_offset = line_offset;
        line_offset += line.len() as u64 + 1;
        if line.is_empty() {
            continue;
        }
        if let Ok(line) = std::str::from_utf8(line) {
            lines.push((current_offset, line.trim_end_matches('\r')));
        }
    }

    const PAGE_LINES: usize = 200;
    let start = lines.len().saturating_sub(PAGE_LINES);
    let selected = &lines[start..];
    let next_offset = selected
        .first()
        .map(|(offset, _)| *offset)
        .filter(|offset| *offset > 0);

    Ok(LogPage {
        entries: selected
            .iter()
            .filter_map(|(offset, line)| {
                parse_log_line(line).map(|mut entry| {
                    entry.offset = *offset;
                    entry
                })
            })
            .collect(),
        next_offset,
        next_after: None,
    })
}

#[tauri::command]
async fn load_log_tail(
    app: AppHandle,
    server_id: String,
    channel: String,
) -> Result<Vec<LogEntry>, String> {
    read_log_tail(&app, &server_id, &channel).await
}

/// Finds a logged message by its IRCv3 `msgid`, scanning the log newest-first.
/// Used to resolve reply parents that are not in the frontend's in-memory window.
#[tauri::command]
async fn find_log_message_by_msgid(
    app: AppHandle,
    server_id: String,
    channel: String,
    msgid: String,
) -> Result<Option<LogEntry>, String> {
    let (_, path) = log_path(&app, &server_id, &channel)?;
    let content = match fs::read_to_string(&path).await {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Failed to read log file: {error}")),
    };
    let needle = format!("\"m\":\"{}\"", msgid.replace('\\', "\\\\").replace('"', "\\\""));
    for line in content.lines().rev() {
        if !line.contains(&needle) {
            continue;
        }
        if let Some(entry) = parse_log_line(line) {
            if entry.msgid.as_deref() == Some(msgid.as_str()) {
                return Ok(Some(entry));
            }
        }
    }
    Ok(None)
}

#[tauri::command]
async fn load_log_page(
    app: AppHandle,
    server_id: String,
    channel: String,
    before: Option<u64>,
    after: Option<u64>,
) -> Result<LogPage, String> {
    if let Some(after_offset) = after {
        read_log_page_forward(&app, &server_id, &channel, after_offset).await
    } else {
        read_log_page(&app, &server_id, &channel, before).await
    }
}

/// Reads up to 200 log lines *strictly after* the given byte offset (line start),
/// continuing forward. Returns `next_after` so the next page can continue from
/// where this one stopped.
async fn read_log_page_forward(
    app: &AppHandle,
    server_id: &str,
    target: &str,
    after: u64,
) -> Result<LogPage, String> {
    let (_, path) = log_path(app, server_id, target)?;
    let mut file = match File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LogPage {
                entries: Vec::new(),
                next_offset: None,
                next_after: None,
            })
        }
        Err(error) => return Err(format!("Failed to open log file: {error}")),
    };

    let file_size = file
        .metadata()
        .await
        .map_err(|error| format!("Failed to read log metadata: {error}"))?
        .len();
    // Sip over the (partial) line that starts exactly at `after`, then collect
    // full lines that begin after it.
    if after >= file_size {
        return Ok(LogPage {
            entries: Vec::new(),
            next_offset: None,
            next_after: None,
        });
    }
    file.seek(SeekFrom::Start(after)).await
        .map_err(|error| format!("Failed to seek log file: {error}"))?;

    const PAGE_LINES: usize = 200;
    const CHUNK_SIZE: usize = 16384;
    let mut lines: Vec<(u64, String)> = Vec::new();
    let mut partial: Vec<u8> = Vec::new();
    let mut line_offset = after;
    let mut skip_current_line = true; // the line beginning at `after` belongs to the previous page
    let mut cursor = after;
    let mut chunk = vec![0u8; CHUNK_SIZE];

    'outer: loop {
        let n = file.read(&mut chunk).await
            .map_err(|error| format!("Failed to read log file: {error}"))?;
        if n == 0 {
            break 'outer;
        }
        let mut i = 0usize;
        while i < n {
            let byte = chunk[i];
            i += 1;
            if byte == b'\n' {
                if !skip_current_line {
                    if let Ok(line) = std::str::from_utf8(&partial) {
                        let line_str = line.trim_end_matches('\r').to_string();
                        if !line_str.is_empty() {
                            lines.push((line_offset, line_str));
                            if lines.len() >= PAGE_LINES {
                                break 'outer;
                            }
                        }
                    }
                }
                partial.clear();
                line_offset = cursor + i as u64;
                skip_current_line = false;
            } else {
                partial.push(byte);
            }
        }
        cursor += n as u64;
    }

    if !skip_current_line && !partial.is_empty() {
        if let Ok(line) = std::str::from_utf8(&partial) {
            let line_str = line.trim_end_matches('\r').to_string();
            if !line_str.is_empty() {
                lines.push((line_offset, line_str));
            }
        }
    }

    let next_after = if lines.len() >= PAGE_LINES {
        lines
            .last()
            .map(|(offset, _)| *offset)
            .filter(|offset| *offset < file_size)
    } else {
        None
    };

    Ok(LogPage {
        entries: lines
            .iter()
            .filter_map(|(offset, line)| {
                parse_log_line(line).map(|mut entry| {
                    entry.offset = *offset;
                    entry
                })
            })
            .collect(),
        next_offset: None,
        next_after,
    })
}

/// Criteria with case-normalized text fields so per-line matching avoids repeated allocations.
struct PreparedSearch {
    terms: Vec<String>,
    phrases: Vec<String>,
    exclude_terms: Vec<String>,
    exclude_phrases: Vec<String>,
    senders: Vec<String>,
    mention: Option<String>,
    after: Option<String>,
    before: Option<String>,
    regexes: Vec<regex::Regex>,
    exclude_regexes: Vec<regex::Regex>,
}

impl PreparedSearch {
    fn new(criteria: &SearchCriteria) -> Self {
        Self {
            terms: criteria.terms.iter().map(|t| t.to_lowercase()).collect(),
            phrases: criteria.phrases.iter().map(|t| t.to_lowercase()).collect(),
            exclude_terms: criteria.exclude_terms.iter().map(|t| t.to_lowercase()).collect(),
            exclude_phrases: criteria.exclude_phrases.iter().map(|t| t.to_lowercase()).collect(),
            senders: criteria.senders.clone(),
            mention: criteria.mention.as_ref().map(|m| m.to_lowercase()),
            after: criteria.after.clone(),
            before: criteria.before.clone(),
            regexes: criteria
                .regexes
                .iter()
                .filter_map(|pattern| regex::Regex::new(pattern).ok())
                .collect(),
            exclude_regexes: criteria
                .exclude_regexes
                .iter()
                .filter_map(|pattern| regex::Regex::new(pattern).ok())
                .collect(),
        }
    }
}

fn line_matches(
    timestamp: &str,
    sender: &str,
    content: &str,
    content_lower: &str,
    search: &PreparedSearch,
) -> bool {
    // Log timestamps are fixed-width `YYYY-MM-DD HH:MM:SS`, so lexicographic compare is chronological.
    if let Some(after) = &search.after {
        if timestamp < after.as_str() {
            return false;
        }
    }
    if let Some(before) = &search.before {
        if timestamp > before.as_str() {
            return false;
        }
    }
    if !search.senders.is_empty() {
        // ANY-of match (the frontend resolves realname queries into nick lists).
        if !search.senders.iter().any(|candidate| sender.eq_ignore_ascii_case(candidate)) {
            return false;
        }
    }
    if let Some(mention) = &search.mention {
        if !content_lower.contains(mention.as_str()) {
            return false;
        }
    }
    for term in &search.terms {
        if !content_lower.contains(term.as_str()) {
            return false;
        }
    }
    for phrase in &search.phrases {
        if !content_lower.contains(phrase.as_str()) {
            return false;
        }
    }
    for excluded in &search.exclude_terms {
        if content_lower.contains(excluded.as_str()) {
            return false;
        }
    }
    for excluded in &search.exclude_phrases {
        if content_lower.contains(excluded.as_str()) {
            return false;
        }
    }
    // Regex literals run against the ORIGINAL-case content; their inline `(?i)` flag
    // handles case-insensitivity without relying on the pre-lowercased copy.
    for re in &search.regexes {
        if !re.is_match(content) {
            return false;
        }
    }
    for re in &search.exclude_regexes {
        if re.is_match(content) {
            return false;
        }
    }
    true
}

/// Streams the whole channel log oldest → newest and returns up to `criteria.limit`
/// NEWEST matches ordered newest-first. Each hit carries the byte offset of its log
/// line so the frontend can jump straight to it via the windowed pagination.
async fn search_log_entries(
    app: &AppHandle,
    server_id: &str,
    target: &str,
    criteria: &SearchCriteria,
) -> Result<Vec<SearchHit>, String> {
    let (_, path) = log_path(app, server_id, target)?;
    let mut file = match File::open(path).await {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new())
        }
        Err(error) => return Err(format!("Failed to open log file: {error}")),
    };

    const CHUNK_SIZE: usize = 65536;
    let limit = criteria.limit.unwrap_or(100).clamp(1, 1000);
    let search = PreparedSearch::new(criteria);
    let is_oldest_first = criteria.order.as_deref() == Some("oldest");

    if is_oldest_first {
        let mut hits: Vec<SearchHit> = Vec::with_capacity(limit.min(1024));
        let start_offset = criteria.after_offset.unwrap_or(0);
        if start_offset > 0 {
            file.seek(SeekFrom::Start(start_offset))
                .await
                .map_err(|error| format!("Failed to seek log file: {error}"))?;
        }

        let mut partial: Vec<u8> = Vec::new();
        let mut line_offset: u64 = start_offset;
        let mut cursor: u64 = start_offset;
        let mut chunk = vec![0u8; CHUNK_SIZE];
        let mut skip_first_line = start_offset > 0;

        'outer: loop {
            let n = file
                .read(&mut chunk)
                .await
                .map_err(|error| format!("Failed to read log file: {error}"))?;
            if n == 0 {
                break 'outer;
            }
            let mut i = 0usize;
            while i < n {
                let byte = chunk[i];
                i += 1;
                if byte == b'\n' {
                    if skip_first_line {
                        skip_first_line = false;
                    } else if !partial.is_empty() {
                        if let Ok(line) = std::str::from_utf8(&partial) {
                            let line_str = line.trim_end_matches('\r');
                            if let Some(entry) = parse_log_line(line_str) {
                                let content_lower = entry.content.to_lowercase();
                                if line_matches(
                                    &entry.timestamp,
                                    &entry.sender,
                                    &entry.content,
                                    &content_lower,
                                    &search,
                                ) {
                                    hits.push(SearchHit {
                                        timestamp: entry.timestamp,
                                        sender: entry.sender,
                                        content: entry.content,
                                        offset: line_offset,
                                    });
                                    if hits.len() >= limit {
                                        break 'outer;
                                    }
                                }
                            }
                        }
                    }
                    partial.clear();
                    line_offset = cursor + i as u64;
                } else {
                    partial.push(byte);
                }
            }
            cursor += n as u64;
        }

        Ok(hits)
    } else {
        // "newest" order (default)
        let max_bound = criteria.before_offset;
        let mut newest_hits: std::collections::VecDeque<SearchHit> =
            std::collections::VecDeque::with_capacity(limit.min(1024));
        let mut partial: Vec<u8> = Vec::new();
        let mut line_offset: u64 = 0;
        let mut cursor: u64 = 0;
        let mut chunk = vec![0u8; CHUNK_SIZE];

        'outer: loop {
            let n = file
                .read(&mut chunk)
                .await
                .map_err(|error| format!("Failed to read log file: {error}"))?;
            if n == 0 {
                break 'outer;
            }
            let mut i = 0usize;
            while i < n {
                let byte = chunk[i];
                i += 1;
                if byte == b'\n' {
                    if let Some(bound) = max_bound {
                        if line_offset >= bound {
                            break 'outer;
                        }
                    }
                    if !partial.is_empty() {
                        if let Ok(line) = std::str::from_utf8(&partial) {
                            let line_str = line.trim_end_matches('\r');
                            if let Some(entry) = parse_log_line(line_str) {
                                let content_lower = entry.content.to_lowercase();
                                if line_matches(
                                    &entry.timestamp,
                                    &entry.sender,
                                    &entry.content,
                                    &content_lower,
                                    &search,
                                ) {
                                    if newest_hits.len() >= limit {
                                        newest_hits.pop_front();
                                    }
                                    newest_hits.push_back(SearchHit {
                                        timestamp: entry.timestamp,
                                        sender: entry.sender,
                                        content: entry.content,
                                        offset: line_offset,
                                    });
                                }
                            }
                        }
                    }
                    partial.clear();
                    line_offset = cursor + i as u64;
                } else {
                    partial.push(byte);
                }
            }
            cursor += n as u64;
        }

        Ok(newest_hits.into_iter().rev().collect())
    }
}

#[tauri::command]
async fn search_log(
    app: AppHandle,
    server_id: String,
    channel: String,
    criteria: SearchCriteria,
) -> Result<Vec<SearchHit>, String> {
    search_log_entries(&app, &server_id, &channel, &criteria).await
}

#[tauri::command]
async fn list_logged_conversations(
    app: AppHandle,
    server_id: String,
) -> Result<Vec<String>, String> {
    let root = app
        .path()
        .app_data_dir()
        .map_err(|error| format!("Failed to resolve application data directory: {error}"))?
        .join("logs");
    let safe_server = safe_log_component(&server_id);
    let server_dir = root.join(safe_server);

    let mut dir = match fs::read_dir(&server_dir).await {
        Ok(dir) => dir,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Failed to read log directory: {e}")),
    };

    let mut logged_targets = Vec::new();
    while let Ok(Some(entry)) = dir.next_entry().await {
        let path = entry.path();
        if path.is_file() {
            if let Some(ext) = path.extension() {
                if ext == "log" {
                    if let Ok(meta) = entry.metadata().await {
                        if meta.len() > 0 {
                            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                                if !stem.starts_with('#') && !stem.starts_with('&') && stem != "***" && !stem.trim().is_empty() {
                                    logged_targets.push(stem.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(logged_targets)
}

#[tauri::command]
async fn delete_last_log_entry(
    app: AppHandle,
    log_state: State<'_, LogState>,
    server_id: String,
    target: String,
    sender: String,
) -> Result<bool, String> {
    remove_last_log_line_internal(&app, &log_state, &server_id, &target, &sender).await
}

#[tauri::command]
async fn connect_irc(
    app: AppHandle,
    state: State<'_, IrcState>,
    log_state: State<'_, LogState>,
    params: IrcConnectParams,
) -> Result<(), String> {
    if handover::LEAVING.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("The app is closing".into());
    }
    let server_id = params.server_id.clone();

    {
        let senders = state.senders.lock().await;
        if senders.contains_key(&server_id) {
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: true,
                    error: None,
                },
            );
            return Ok(());
        }
    }

    let primary_nickname = params
        .nicknames
        .first()
        .cloned()
        .unwrap_or_else(|| "ReactUser".to_string());
    let alt_nicknames = if params.nicknames.len() > 1 {
        params.nicknames[1..].to_vec()
    } else {
        Vec::new()
    };

    let mut options = std::collections::HashMap::new();
    options.insert("away-notify".to_string(), "".to_string());
    options.insert("server-time".to_string(), "".to_string());
    options.insert("batch".to_string(), "".to_string());
    options.insert("echo-message".to_string(), "".to_string());
    options.insert("znc.in/server-time-iso".to_string(), "".to_string());
    options.insert("znc.in/self-message".to_string(), "".to_string());

    let config = Config {
        nickname: Some(primary_nickname.clone()),
        username: params
            .username
            .filter(|s| !s.is_empty())
            .or(Some(primary_nickname.clone())),
        realname: params
            .realname
            .filter(|s| !s.is_empty())
            .or(Some(primary_nickname.clone())),
        password: params.password.filter(|s| !s.is_empty()),
        alt_nicks: alt_nicknames,
        server: Some(params.host),
        port: Some(params.port),
        channels: vec![],
        use_tls: Some(params.use_tls),
        ping_time: Some(15),
        // A slow link must not look like a dead one: dropping it starts the reconnect loop.
        ping_timeout: Some(30),
        options,
        ..Config::default()
    };

    let channels_to_join = params.channels.clone();

    log::info!(
        "Connecting to IRC with nick: {:?}, alt_nicks: {:?}, user: {:?}, realname: {:?}",
        config.nickname,
        config.alt_nicks,
        config.username,
        config.realname
    );

    let pwd = config.password.clone();
    let nick_str = config.nickname.clone().unwrap_or_default();
    let user_str = config.username.clone().unwrap_or_default();
    let realname_str = config.realname.clone().unwrap_or_default();

    let mut client = Client::from_config(config).await.map_err(|e| {
        let err_msg = e.to_string();
        let _ = app.emit(
            "irc_status",
            IrcStatusEvent {
                server_id: server_id.clone(),
                connected: false,
                error: Some(err_msg.clone()),
            },
        );
        err_msg
    })?;

    // Start IRCv3 capability negotiation properly
    let _ = client.send(Command::Raw("CAP".to_string(), vec!["LS".to_string(), "302".to_string()]));

    // Send registration details manually (we don't use client.identify() because it sends CAP END prematurely)
    if let Some(p) = pwd {
        let _ = client.send(Command::PASS(p));
    }
    let _ = client.send(Command::NICK(nick_str));
    let _ = client.send(Command::USER(
        user_str,
        "8".to_owned(),
        realname_str,
    ));

    let sender = client.sender();
    state.senders.lock().await.insert(server_id.clone(), sender);
    state
        .nicknames
        .lock()
        .await
        .insert(server_id.clone(), primary_nickname.clone());

    let stream_server_id = server_id.clone();
    let senders_clone = state.senders.clone();
    let nicknames_clone = state.nicknames.clone();
    let channel_members_clone = state.channel_members.clone();
    let recent_sent_clone = state.recent_sent_messages.clone();
    let raw_log_clone = state.raw_log.clone();
    let ignore_list_clone = state.ignore_list.clone();
    let server_caps_clone = state.server_caps.clone();
    let app_clone = app.clone();
    let log_state_clone = LogState {
        writers: log_state.writers.clone(),
    };
    
    let initial_channels = channels_to_join.clone();
    let parse_legacy_znc_timestamps = params.parse_legacy_znc_timestamps;
    let on_connect_commands = params.on_connect_commands.clone();

    tauri::async_runtime::spawn(async move {
        let mut stream = match client.stream() {
            Ok(s) => s,
            Err(e) => {
                let err_msg = e.to_string();
                log::error!(
                    "Failed to open stream for server {}: {}",
                    stream_server_id,
                    err_msg
                );
                senders_clone.lock().await.remove(&stream_server_id);
                nicknames_clone.lock().await.remove(&stream_server_id);
                server_caps_clone.lock().await.remove(&stream_server_id);
                let _ = app_clone.emit(
                    "irc_status",
                    IrcStatusEvent {
                        server_id: stream_server_id,
                        connected: false,
                        error: Some(err_msg),
                    },
                );
                return;
            }
        };

        let mut last_error: Option<String> = None;
        let mut motd_buffer: Vec<String> = Vec::new();
        // 353 lines are accumulated per channel and published as one full roster on 366,
        // otherwise every chunk of a large channel would overwrite the previous one.
        let mut names_buffer: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
        // WHOIS numerics are collected per nick and published as one event on 318 (end of WHOIS).
        let mut whois_buffer: std::collections::HashMap<String, Vec<(String, String)>> = std::collections::HashMap::new();
        // When we last answered a CTCP VERSION from each nick: anyone can ask, so the answers are rate limited.
        let mut version_replied: std::collections::HashMap<String, std::time::Instant> = std::collections::HashMap::new();
        let mut pending_cap_req: Vec<String> = Vec::new();
        let mut registered = false;

        while let Some(message_res) = stream.next().await {
            match message_res {
                Ok(message) => {
                    log::info!("IRC [{}] Received: {:?}", stream_server_id, message.command);
                    push_raw(&raw_log_clone, &stream_server_id, "rx", &message.to_string()).await;
                    match message.command {
                        Command::CAP(_, ref subcmd, ref cap_name, ref extra) => {
                            let sub_str = format!("{:?}", subcmd);
                            if sub_str == "LS" {
                                let is_multiline = cap_name.as_deref() == Some("*");
                                let caps_chunk = if is_multiline {
                                    extra.as_deref().unwrap_or("")
                                } else {
                                    extra.as_deref().unwrap_or_else(|| cap_name.as_deref().unwrap_or(""))
                                };
                                for token in caps_chunk.split_whitespace() {
                                    let cap_base = token.split('=').next().unwrap_or(token);
                                    if WANTED_CAPS.contains(&cap_base) && !pending_cap_req.iter().any(|c| c == cap_base) {
                                        pending_cap_req.push(cap_base.to_string());
                                    }
                                }
                                if !is_multiline {
                                    if !pending_cap_req.is_empty() {
                                        if let Some(sender) = senders_clone.lock().await.get(&stream_server_id) {
                                            log::info!(
                                                "IRC [{}] Requesting capabilities: {:?}",
                                                stream_server_id,
                                                pending_cap_req
                                            );
                                            let _ = sender.send(Command::Raw(
                                                "CAP".to_string(),
                                                vec!["REQ".to_string(), pending_cap_req.join(" ")],
                                            ));
                                        }
                                    } else if !registered {
                                        if let Some(sender) = senders_clone.lock().await.get(&stream_server_id) {
                                            let _ = sender.send(Command::Raw(
                                                "CAP".to_string(),
                                                vec!["END".to_string()],
                                            ));
                                        }
                                    }
                                }
                            } else if sub_str == "ACK" || sub_str == "NAK" {
                                if sub_str == "ACK" {
                                    let caps = [cap_name.as_deref(), extra.as_deref()]
                                        .into_iter()
                                        .flatten()
                                        .filter(|value| !value.is_empty())
                                        .collect::<Vec<_>>()
                                        .join(" ");
                                    if !caps.is_empty() {
                                        let mut map = server_caps_clone.lock().await;
                                        let entry = map.entry(stream_server_id.clone()).or_default();
                                        for cap in caps.split_whitespace() {
                                            let cap_base = cap.split('=').next().unwrap_or(cap);
                                            entry.insert(cap_base.to_ascii_lowercase());
                                        }
                                        log::info!("IRC [{}] CAP ACK: {:?}", stream_server_id, entry);
                                        let (edit, redact) = message_caps_for(Some(&*entry));
                                        let _ = app_clone.emit(
                                            "irc_caps",
                                            IrcCapsEvent {
                                                server_id: stream_server_id.clone(),
                                                edit,
                                                redact,
                                            },
                                        );
                                    }
                                } else {
                                    log::warn!("IRC [{}] CAP NAK: {:?} {:?}", stream_server_id, cap_name, extra);
                                }
                                if !registered {
                                    if let Some(sender) = senders_clone.lock().await.get(&stream_server_id) {
                                        let _ = sender.send(Command::Raw(
                                            "CAP".to_string(),
                                            vec!["END".to_string()],
                                        ));
                                    }
                                }
                            } else if sub_str == "NEW" {
                                let caps_chunk = [cap_name.as_deref(), extra.as_deref()]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                let mut requested = Vec::new();
                                for token in caps_chunk.split_whitespace() {
                                    let cap_base = token.split('=').next().unwrap_or(token);
                                    if WANTED_CAPS.contains(&cap_base) {
                                        requested.push(cap_base.to_string());
                                    }
                                }
                                if !requested.is_empty() {
                                    if let Some(sender) = senders_clone.lock().await.get(&stream_server_id) {
                                        log::info!("IRC [{}] CAP NEW received, requesting: {:?}", stream_server_id, requested);
                                        let _ = sender.send(Command::Raw(
                                            "CAP".to_string(),
                                            vec!["REQ".to_string(), requested.join(" ")],
                                        ));
                                    }
                                }
                            } else if sub_str == "DEL" {
                                let caps_chunk = [cap_name.as_deref(), extra.as_deref()]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(" ");
                                if let Some(entry) = server_caps_clone.lock().await.get_mut(&stream_server_id) {
                                    for cap in caps_chunk.split_whitespace() {
                                        let cap_base = cap.trim_start_matches(['-', '~', '=']).split('=').next().unwrap_or(cap);
                                        entry.remove(&cap_base.to_ascii_lowercase());
                                    }
                                }
                            }
                        },
                        Command::PRIVMSG(ref channel, ref raw_content) | Command::NOTICE(ref channel, ref raw_content) => {
                            let mut content = raw_content.clone();
                            // CTCP VERSION from another user: answer it and keep the request out of the chat.
                            if matches!(message.command, Command::PRIVMSG(..)) && raw_content.trim_matches('\u{1}') == "VERSION" {
                                if let Some(Prefix::Nickname(nick, _, _)) = message.prefix.as_ref().filter(|_| LUNA_HANDSHAKE.load(std::sync::atomic::Ordering::Relaxed)) {
                                    // At most one answer per nick every 10 s: a flood of requests must not become a flood of answers.
                                    let now = std::time::Instant::now();
                                    version_replied.retain(|_, at| now.duration_since(*at) < std::time::Duration::from_secs(10));
                                    let recently = version_replied.insert(nick.to_ascii_lowercase(), now).is_some();
                                    if !recently && version_replied.len() <= 200 {
                                        if let Some(sender) = senders_clone.lock().await.get(&stream_server_id) {
                                            let _ = sender.send(Command::NOTICE(
                                                nick.clone(),
                                                format!("\u{1}VERSION Luna IRC {}\u{1}", env!("CARGO_PKG_VERSION")),
                                            ));
                                        }
                                    }
                                }
                                continue;
                            }
                            let (msgid, reply_to_msgid) = extract_reply_tags(&message.tags);
                            if let Some(edit_of) = irc_tag_value(&message.tags, &["draft/edit"]) {
                                let edit_sender = match message.prefix.as_ref() {
                                    Some(Prefix::Nickname(nick, _, _)) => nick.clone(),
                                    Some(Prefix::ServerName(name)) => name.clone(),
                                    None => String::new(),
                                };
                                if matches!(message.command, Command::PRIVMSG(..))
                                    && !edit_sender.is_empty()
                                    && !edit_of.trim().is_empty()
                                {
                                    let is_self_sender = nicknames_clone
                                        .lock()
                                        .await
                                        .get(&stream_server_id)
                                        .is_some_and(|n| n.eq_ignore_ascii_case(&edit_sender));
                                    let log_target = log_target_for(channel, &edit_sender, is_self_sender);
                                    if let Err(error) = rewrite_log_message(
                                        &app_clone,
                                        &log_state_clone,
                                        &stream_server_id,
                                        &log_target,
                                        &edit_of,
                                        Some(&edit_sender),
                                        Some(raw_content),
                                    )
                                    .await
                                    {
                                        log::error!("Failed to log message edit: {}", error);
                                    }
                                    let _ = app_clone.emit(
                                        "irc_message_edit",
                                        IrcMessageEditEvent {
                                            server_id: stream_server_id.clone(),
                                            channel: log_target,
                                            sender: edit_sender,
                                            msgid: edit_of,
                                            content: raw_content.clone(),
                                        },
                                    );
                                    continue;
                                }
                            }
                            if let Some(source) = message.prefix {
                                let sender_name = match source.clone() {
                                    Prefix::Nickname(nick, user, host) => {
                                        emit_user_host(&app_clone, &stream_server_id, &nick, &user, &host, None);
                                        nick
                                    }
                                    Prefix::ServerName(name) => name,
                                };
                                let own_nickname =
                                    nicknames_clone.lock().await.get(&stream_server_id).cloned();
                                let is_self_sender = own_nickname.as_deref().is_some_and(|nickname| {
                                    nickname.eq_ignore_ascii_case(&sender_name)
                                });

                                if !is_self_sender {
                                    if let Prefix::Nickname(nick, user, host) = &source {
                                        let ignored = ignore_list_clone
                                            .lock()
                                            .await
                                            .iter()
                                            .any(|mask| ignore_matches(mask, nick, user, host));
                                        // Chat messages go on: the frontend hides them behind "show anyway".
                                        let hideable = matches!(message.command, Command::PRIVMSG(..))
                                            && (!raw_content.starts_with('\u{1}') || raw_content.starts_with("\u{1}ACTION "));
                                        if ignored && !hideable {
                                            continue;
                                        }
                                    }
                                }

                                // Answer to our VERSION probe (luna-peers.ts): a Luna says so, any other client's answer is dropped.
                                if let (Command::NOTICE(..), Some(version)) = (&message.command, raw_content.strip_prefix("\u{1}VERSION ")) {
                                    if let Some(luna) = version.trim_end_matches('\u{1}').strip_prefix("Luna IRC ") {
                                        if !is_self_sender {
                                            let _ = app_clone.emit(
                                                "irc_luna_hello",
                                                IrcLunaCtcpEvent {
                                                    server_id: stream_server_id.clone(),
                                                    sender: sender_name.clone(),
                                                    target: channel.clone(),
                                                    notice: true,
                                                    // Only the version: anything after it is the sender's own text, not a feature.
                                                    // "ver" tells the frontend this peer was found by the probe, so its features are still unknown.
                                                    body: format!("{} react ver", luna.split_whitespace().next().unwrap_or_default()),
                                                },
                                            );
                                        }
                                    }
                                    continue;
                                }
                                if let Some(body) = raw_content.strip_prefix("\u{1}LUNAAVATAR ") {
                                    if !is_self_sender {
                                        let _ = app_clone.emit(
                                            "irc_avatar",
                                            IrcLunaCtcpEvent {
                                                server_id: stream_server_id.clone(),
                                                sender: sender_name.clone(),
                                                target: channel.clone(),
                                                notice: matches!(message.command, Command::NOTICE(..)),
                                                body: body.trim_end_matches('\u{1}').to_string(),
                                            },
                                        );
                                    }
                                    continue;
                                }
                                if let Some(body) = raw_content.strip_prefix("\u{1}LUNA HELLO") {
                                    if !is_self_sender {
                                        let _ = app_clone.emit(
                                            "irc_luna_hello",
                                            IrcLunaCtcpEvent {
                                                server_id: stream_server_id.clone(),
                                                sender: sender_name.clone(),
                                                target: channel.clone(),
                                                notice: matches!(message.command, Command::NOTICE(..)),
                                                body: body.trim_end_matches('\u{1}').trim().to_string(),
                                            },
                                        );
                                    }
                                    continue;
                                }
                                {
                                    if let Some(body) = raw_content.strip_prefix("\u{1}LUNAREACT ") {
                                        if let Some((add, emoji, author, hash, named_channel)) =
                                            parse_reaction(body.trim_end_matches('\u{1}'))
                                        {
                                            let _ = app_clone.emit(
                                                "irc_reaction",
                                                IrcReactionEvent {
                                                    server_id: stream_server_id.clone(),
                                                    target: named_channel
                                                        .unwrap_or_else(|| log_target_for(channel, &sender_name, is_self_sender)),
                                                    sender: sender_name.clone(),
                                                    author,
                                                    hash,
                                                    emoji,
                                                    add,
                                                },
                                            );
                                        }
                                        continue;
                                    }
                                }

                                let timestamp = extract_message_timestamp(&message.tags, &mut content, parse_legacy_znc_timestamps);

                                if is_self_sender {
                                    let mut recent = recent_sent_clone.lock().await;
                                    recent.retain(|m| m.timestamp.elapsed() < std::time::Duration::from_secs(10));
                                    
                                    let target_check = channel.clone();
                                    if let Some(pos) = recent.iter().position(|m| {
                                        m.server_id == stream_server_id
                                            && m.target.eq_ignore_ascii_case(&target_check)
                                            && m.content == content
                                    }) {
                                        let matched = recent.remove(pos);
                                        if let (Some(msgid_val), Some(lid)) = (msgid.as_ref(), matched.local_id.as_ref()) {
                                            if let Err(error) = patch_log_msgid(
                                                &app_clone,
                                                &log_state_clone,
                                                &stream_server_id,
                                                &channel,
                                                lid,
                                                msgid_val,
                                            )
                                            .await
                                            {
                                                log::warn!("Failed to store msgid for own message: {}", error);
                                            }
                                            let _ = app_clone.emit(
                                                "irc_self_msgid",
                                                IrcSelfMsgidEvent {
                                                    server_id: stream_server_id.clone(),
                                                    channel: channel.clone(),
                                                    local_id: lid.clone(),
                                                    msgid: msgid_val.clone(),
                                                },
                                            );
                                        }
                                        continue;
                                    }
                                }

                                let (stripped, compat_nick, compat_preview) = strip_compat_reply(&content);
                                content = stripped;

                                let is_znc_buffer_notice = sender_name == "***"
                                    || content.contains("Buffer Playback")
                                    || content.contains("Playback Complete.");
                                let is_system = is_znc_buffer_notice || matches!(message.command, Command::NOTICE(..));

                                let mut log_id: Option<String> = None;
                                if sender_name != "***" && !sender_name.trim().is_empty() && !channel.trim().is_empty() {
                                    let log_target = if channel.starts_with('#') || channel.starts_with('&') {
                                        channel.clone()
                                    } else if is_self_sender {
                                        channel.clone()
                                    } else {
                                        sender_name.clone()
                                    };
                                    match append_log_line_at(
                                        &app_clone,
                                        &log_state_clone,
                                        &stream_server_id,
                                        &log_target,
                                        &sender_name,
                                        &content,
                                        inbound_log_meta(
                                            &msgid,
                                            &reply_to_msgid,
                                            &content,
                                            &compat_nick,
                                            &compat_preview,
                                        ),
                                        timestamp.as_deref(),
                                    )
                                    .await
                                    {
                                        Ok(id) if !id.is_empty() => log_id = Some(id),
                                        Ok(_) => {}
                                        Err(error) => log::error!("Failed to log IRC message: {}", error),
                                    }
                                }

                                let payload = IrcMessage {
                                    server_id: stream_server_id.clone(),
                                    sender: sender_name.clone(),
                                    content,
                                    channel: channel.clone(),
                                    is_system,
                                    timestamp,
                                    msgid,
                                    reply_to_msgid,
                                    reply_nick: compat_nick,
                                    reply_preview: compat_preview,
                                    log_id,
                                };
                                let _ = app_clone.emit("irc_message", payload);

                                if sender_name != "***" && !sender_name.contains('*') && !sender_name.trim().is_empty() && channel.starts_with('#') {
                                    let payload_users = IrcUserEvent {
                                        server_id: stream_server_id.clone(),
                                        channel: channel.clone(),
                                        users: vec![sender_name],
                                        event_type: "JOIN".to_string(),
                                    };
                                    let _ = app_clone.emit("irc_user_event", payload_users);
                                }
                            }
                        }
                        Command::JOIN(channel, _, ref extended_realname) => {
                            if let Some(source) = message.prefix {
                                // extended-join: `JOIN #chan account :realname` (account `*` = none)
                                let join_realname = extended_realname
                                    .as_ref()
                                    .map(|r| r.trim().to_string())
                                    .filter(|r| !r.is_empty());
                                let sender_name = match source.clone() {
                                    Prefix::Nickname(nick, user, host) => {
                                        emit_user_host(&app_clone, &stream_server_id, &nick, &user, &host, join_realname);
                                        nick
                                    }
                                    Prefix::ServerName(name) => name,
                                };
                                let full_source = match source {
                                    Prefix::Nickname(nick, user, host) => {
                                        format!("{} ({}@{})", nick, user, host)
                                    }
                                    Prefix::ServerName(name) => name,
                                };
                                let ev_time = extract_message_timestamp(&message.tags, &mut String::new(), false);
                                let sys_content = format!("{} has joined", full_source);
                                let log_id = append_log_line_at(
                                    &app_clone,
                                    &log_state_clone,
                                    &stream_server_id,
                                    &channel,
                                    "System",
                                    &sys_content,
                                    None,
                                    ev_time.as_deref(),
                                )
                                .await
                                .ok()
                                .filter(|id| !id.is_empty());
                                let payload = IrcMessage {
                                    timestamp: ev_time,
                                    log_id,
                                    ..IrcMessage::system(stream_server_id.clone(), sender_name.clone(), sys_content, channel.clone())
                                };
                                let _ = app_clone.emit("irc_message", payload);

                                let payload_users = IrcUserEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: channel.clone(),
                                    users: vec![sender_name.clone()],
                                    event_type: "JOIN".to_string(),
                                };
                                let _ = app_clone.emit("irc_user_event", payload_users);

                                // Track membership for QUIT routing
                                let cm_key = format!("{}\x00{}", stream_server_id, channel.to_lowercase());
                                channel_members_clone.lock().await
                                    .entry(cm_key)
                                    .or_default()
                                    .insert(sender_name.to_lowercase());

                                let my_nick = nicknames_clone.lock().await.get(&stream_server_id).cloned();
                                if let Some(ref nick) = my_nick {
                                    if nick.eq_ignore_ascii_case(&sender_name) {
                                        if let Some(s) = senders_clone.lock().await.get(&stream_server_id) {
                                            let _ = s.send(Command::Raw("MODE".to_string(), vec![channel.clone()]));
                                        }
                                    }
                                }
                            }
                        }
                        Command::PART(channel, ref comment_opt) => {
                            if let Some(source) = message.prefix {
                                let sender_name = match source.clone() {
                                    Prefix::Nickname(nick, _, _) => nick,
                                    Prefix::ServerName(name) => name,
                                };
                                let full_source = match source {
                                    Prefix::Nickname(nick, user, host) => {
                                        format!("{} ({}@{})", nick, user, host)
                                    }
                                    Prefix::ServerName(name) => name,
                                };
                                let ev_time = extract_message_timestamp(&message.tags, &mut String::new(), false);
                                let sys_content = match comment_opt {
                                    Some(reason) if !reason.trim().is_empty() => {
                                        format!("{} has left ({})", full_source, reason.trim())
                                    }
                                    _ => format!("{} has left", full_source),
                                };
                                let log_id = append_log_line_at(
                                    &app_clone,
                                    &log_state_clone,
                                    &stream_server_id,
                                    &channel,
                                    "System",
                                    &sys_content,
                                    None,
                                    ev_time.as_deref(),
                                )
                                .await
                                .ok()
                                .filter(|id| !id.is_empty());
                                let payload = IrcMessage {
                                    timestamp: ev_time,
                                    log_id,
                                    ..IrcMessage::system(stream_server_id.clone(), sender_name.clone(), sys_content, channel.clone())
                                };
                                let _ = app_clone.emit("irc_message", payload);

                                let payload_users = IrcUserEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: channel.clone(),
                                    users: vec![sender_name.clone()],
                                    event_type: "PART".to_string(),
                                };
                                let _ = app_clone.emit("irc_user_event", payload_users);

                                // Remove from membership tracking
                                let cm_key = format!("{}\x00{}", stream_server_id, channel.to_lowercase());
                                if let Some(set) = channel_members_clone.lock().await.get_mut(&cm_key) {
                                    set.remove(&sender_name.to_lowercase());
                                }
                }
                        }
                        Command::QUIT(ref comment_opt) => {
                            if let Some(source) = message.prefix {
                                let sender_name = match source.clone() {
                                    Prefix::Nickname(nick, _, _) => nick,
                                    Prefix::ServerName(name) => name,
                                };
                                let full_source = match source {
                                    Prefix::Nickname(nick, user, host) => {
                                        format!("{} ({}@{})", nick, user, host)
                                    }
                                    Prefix::ServerName(name) => name,
                                };
                                let sys_content = match comment_opt {
                                    Some(reason) if !reason.trim().is_empty() => {
                                        format!("{} has quit ({})", full_source, reason.trim())
                                    }
                                    _ => format!("{} has quit", full_source),
                                };

                                let sender_lower = sender_name.to_lowercase();
                                let prefix = format!("{}\x00", stream_server_id);
                                let mut matched_channels: Vec<String> = Vec::new();
                                let mut all_server_channels: Vec<String> = Vec::new();
                                {
                                    let mut cm = channel_members_clone.lock().await;
                                    let keys: Vec<String> = cm.keys()
                                        .filter(|k| k.starts_with(&prefix))
                                        .cloned()
                                        .collect();
                                    for key in keys {
                                        let chan = key[prefix.len()..].to_string();
                                        all_server_channels.push(chan.clone());
                                        if let Some(set) = cm.get_mut(&key) {
                                            if set.remove(&sender_lower) {
                                                matched_channels.push(chan);
                                            }
                                        }
                                    }
                                }

                                let target_channels = if !matched_channels.is_empty() {
                                    matched_channels
                                } else {
                                    all_server_channels
                                };

                                if target_channels.is_empty() {
                                    let payload = IrcMessage::system(
                                        stream_server_id.clone(),
                                        sender_name.clone(),
                                        sys_content.clone(),
                                        "".to_string(),
                                    );
                                    let _ = app_clone.emit("irc_message", payload);

                                    let payload_users = IrcUserEvent {
                                        server_id: stream_server_id.clone(),
                                        channel: "".to_string(),
                                        users: vec![sender_name.clone()],
                                        event_type: "QUIT".to_string(),
                                    };
                                    let _ = app_clone.emit("irc_user_event", payload_users);
                                } else {
                                    for chan in &target_channels {
                                        log_system_line(&app_clone, &log_state_clone, &stream_server_id, chan, &sys_content).await;
                                        let payload = IrcMessage::system(
                                            stream_server_id.clone(),
                                            sender_name.clone(),
                                            sys_content.clone(),
                                            chan.clone(),
                                        );
                                        let _ = app_clone.emit("irc_message", payload);

                                        let payload_users = IrcUserEvent {
                                            server_id: stream_server_id.clone(),
                                            channel: chan.clone(),
                                            users: vec![sender_name.clone()],
                                            event_type: "QUIT".to_string(),
                                        };
                                        let _ = app_clone.emit("irc_user_event", payload_users);
                                    }
                                }
                            }
                        }
                        Command::Response(Response::RPL_LISTSTART, _) => {
                            let _ = app_clone.emit("irc_list_start", IrcListServerEvent { server_id: stream_server_id.clone() });
                        }
                        Command::Response(Response::RPL_LIST, ref args) => {
                            // 322: <me> <channel> <visible users> :<topic>
                            if args.len() >= 3 {
                                let users = args[2].trim().parse::<u32>().unwrap_or(0);
                                let topic = args.get(3).cloned().unwrap_or_default();
                                let _ = app_clone.emit("irc_list_item", IrcListItemEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: args[1].clone(),
                                    users,
                                    topic,
                                });
                            }
                        }
                        Command::Response(Response::RPL_LISTEND, _) => {
                            let _ = app_clone.emit("irc_list_end", IrcListServerEvent { server_id: stream_server_id.clone() });
                        }
                        Command::Response(Response::RPL_NAMREPLY, ref args) => {
                            if let Some(channel) = names_reply_channel(args) {
                                let buf = names_buffer.entry(channel.to_lowercase()).or_default();
                                for token in names_reply_tokens(args) {
                                    // userhost-in-names sends `@nick!user@host`; keep only `@nick`
                                    // in the roster and publish the host separately.
                                    let (prefixes, nick, userhost) = parse_names_token(&token);
                                    if nick.is_empty() {
                                        continue;
                                    }
                                    if let Some((user, host)) = userhost {
                                        emit_user_host(&app_clone, &stream_server_id, &nick, &user, &host, None);
                                    }
                                    buf.push(format!("{}{}", prefixes, nick));
                                }
                            }
                        }
                        Command::Response(Response::RPL_ENDOFNAMES, ref args) => {
                            let channel = match names_reply_channel(args) {
                                Some(c) => c,
                                None => continue,
                            };
                            let users = names_buffer.remove(&channel.to_lowercase()).unwrap_or_default();
                            // A 366 with no buffered 353s means we failed to parse the roster.
                            // Publishing that as an empty NAMES list would wipe everyone but us.
                            if users.is_empty() {
                                log::warn!(
                                    "IRC [{}] End of NAMES for {} with an empty roster; keeping the current list",
                                    stream_server_id,
                                    channel
                                );
                                continue;
                            }
                            let strip = &['@', '+', '%', '~', '&'][..];
                            let ops: Vec<String> = users
                                .iter()
                                .filter(|t| t.starts_with(&['@', '%', '~', '&'][..]))
                                .map(|t| t.trim_start_matches(strip).to_string())
                                .collect();

                            // Replace (not merge) backend membership so QUIT routing never
                            // keeps nicks that disappeared while we weren't looking.
                            {
                                let cm_key = format!("{}\x00{}", stream_server_id, channel.to_lowercase());
                                let mut cm = channel_members_clone.lock().await;
                                let set = cm.entry(cm_key).or_default();
                                set.clear();
                                for token in &users {
                                    set.insert(token.trim_start_matches(strip).to_lowercase());
                                }
                            }

                            let payload = IrcUserEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                users,
                                event_type: "NAMES".to_string(),
                            };
                            let _ = app_clone.emit("irc_user_event", payload);

                            let ops_payload = IrcOpsEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                ops,
                            };
                            let _ = app_clone.emit("irc_ops_event", ops_payload);

                            // WHO answers with a line per user, so a big channel is asked at most every 10 s.
                            let who_key = format!("who|{stream_server_id}|{}", channel.to_ascii_lowercase());
                            if cooldown_ok(who_key, std::time::Duration::from_secs(10)) {
                                if let Some(sender) = senders_clone.lock().await.get(&stream_server_id) {
                                    let _ = sender.send(Command::WHO(Some(channel), None));
                                }
                            }
                        }
                        Command::Response(Response::RPL_WELCOME, ref args) => {
                            registered = true;
                            if let Some(welcome_nick) = args.first() {
                                nicknames_clone
                                    .lock()
                                    .await
                                    .insert(stream_server_id.clone(), welcome_nick.clone());
                                let _ = app_clone.emit(
                                    "irc_welcome_nick",
                                    IrcWelcomeNickEvent {
                                        server_id: stream_server_id.clone(),
                                        welcome_nick: welcome_nick.clone(),
                                    },
                                );
                            }
                            let _ = app_clone.emit(
                                "irc_status",
                                IrcStatusEvent {
                                    server_id: stream_server_id.clone(),
                                    connected: true,
                                    error: None,
                                },
                            );
                            let welcome_sender = senders_clone.lock().await.get(&stream_server_id).cloned();
                            if let Some(s) = welcome_sender {
                                // Startup commands run in their own task so `/wait` never stalls the read loop;
                                // the channels are joined afterwards (e.g. once NickServ has identified us).
                                let steps: Vec<StartupStep> = on_connect_commands
                                    .iter()
                                    .filter_map(|line| parse_startup_line(line))
                                    .collect();
                                let channels = initial_channels.clone();
                                tauri::async_runtime::spawn(async move {
                                    for step in steps {
                                        match step {
                                            StartupStep::Wait(duration) => tokio::time::sleep(duration).await,
                                            StartupStep::Send(cmd, params) => {
                                                if let Err(error) = s.send(Command::Raw(cmd, params)) {
                                                    log::warn!("On-connect command failed: {}", error);
                                                    return;
                                                }
                                                tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                                            }
                                        }
                                    }
                                    for chan in &channels {
                                        let mut formatted = chan.name.clone();
                                        if !formatted.starts_with('#') {
                                            formatted = format!("#{}", formatted);
                                        }
                                        let key = chan.password.clone().filter(|p| !p.trim().is_empty());
                                        if let Some(k) = key {
                                            let _ = s.send(Command::JOIN(formatted, Some(k), None));
                                        } else {
                                            let _ = s.send_join(&formatted);
                                        }
                                    }
                                });
                            }
                        }
                        Command::ERROR(ref reason) => {
                            log::error!("IRC [{}] Received ERROR: {}", stream_server_id, reason);
                            last_error = Some(reason.clone());
                            let _ = app_clone.emit(
                                "irc_status",
                                IrcStatusEvent {
                                    server_id: stream_server_id.clone(),
                                    connected: false,
                                    error: Some(reason.clone()),
                                },
                            );
                            senders_clone.lock().await.remove(&stream_server_id);
                            nicknames_clone.lock().await.remove(&stream_server_id);
                            server_caps_clone.lock().await.remove(&stream_server_id);
                            break;
                        }
                        Command::Response(Response::ERR_CHANOPRIVSNEEDED, ref args) => {
                            let channel = args.get(1).cloned().unwrap_or_default();
                            let reason = args.get(2).cloned().unwrap_or_else(|| "You're not channel operator".to_string());
                            
                            let msg_payload = IrcMessage::system(
                                stream_server_id.clone(),
                                "System".to_string(),
                                format!("Permission Denied: {}", reason),
                                channel.clone(),
                            );
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcTopicErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                error: reason.clone(),
                            };
                            let _ = app_clone.emit("irc_topic_error", err_payload);

                            let mode_err_payload = IrcModeErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                error: format!("Permission Denied: {}", reason),
                            };
                            let _ = app_clone.emit("irc_mode_error", mode_err_payload);

                            if !channel.is_empty() {
                                if let Some(s) = senders_clone.lock().await.get(&stream_server_id) {
                                    let formatted = if channel.starts_with('#') || channel.starts_with('&') {
                                        channel
                                    } else {
                                        format!("#{}", channel)
                                    };
                                    let _ = s.send(Command::Raw("NAMES".to_string(), vec![formatted]));
                                }
                            }
                        }
                        Command::Response(Response::ERR_CANNOTSENDTOCHAN, ref args) => {
                            let channel = args.get(1).cloned().unwrap_or_default();
                            let reason = args.get(2).cloned().unwrap_or_else(|| "Cannot send to channel".to_string());
                            let sender_name = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_else(|| "You".to_string());
                            let _ = remove_last_log_line_internal(&app_clone, &log_state_clone, &stream_server_id, &channel, &sender_name).await;

                            let msg_payload = IrcMessage::system(
                                stream_server_id.clone(),
                                "System".to_string(),
                                format!("Error: {} ({})", reason, channel),
                                channel.clone(),
                            );
                            let _ = app_clone.emit("irc_message", msg_payload);
                        }
                        Command::Response(Response::ERR_UNKNOWNMODE, ref args) => {
                            let mode_flag = args.get(1).cloned().unwrap_or_default();
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| format!("Unknown mode flag '{}'", mode_flag));
                            let err_msg = format!("Unknown mode flag '{}': {}", mode_flag, reason);

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Mode error: {}", err_msg), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcModeErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: err_msg,
                            };
                            let _ = app_clone.emit("irc_mode_error", err_payload);
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "TAGMSG" => {
                            if let (Some(Prefix::Nickname(nick, user, host)), Some(target)) =
                                (message.prefix.as_ref(), args.first())
                            {
                                let own = nicknames_clone.lock().await.get(&stream_server_id).cloned();
                                let is_self = own.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(nick));
                                let ignored = ignore_list_clone
                                    .lock()
                                    .await
                                    .iter()
                                    .any(|mask| ignore_matches(mask, nick, user, host));
                                if let (false, false, Some(typing)) =
                                    (is_self, ignored, irc_tag_value(&message.tags, &["typing", "draft/typing"]))
                                {
                                    let _ = app_clone.emit(
                                        "irc_typing",
                                        IrcTypingEvent {
                                            server_id: stream_server_id.clone(),
                                            target: log_target_for(target, nick, false),
                                            sender: nick.clone(),
                                            state: typing,
                                        },
                                    );
                                }
                                if let (false, false, Some(hello)) =
                                    (is_self, ignored, irc_tag_value(&message.tags, &[HELLO_TAG]))
                                {
                                    let _ = app_clone.emit(
                                        "irc_luna_hello",
                                        IrcLunaCtcpEvent {
                                            server_id: stream_server_id.clone(),
                                            sender: nick.clone(),
                                            target: target.clone(),
                                            notice: false,
                                            body: hello.replacen(':', " ", 1),
                                        },
                                    );
                                }
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "472" => {
                            let mode_flag = args.get(1).cloned().unwrap_or_default();
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| format!("Unknown mode flag '{}'", mode_flag));
                            let err_msg = format!("Unknown mode flag '{}': {}", mode_flag, reason);

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Mode error: {}", err_msg), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcModeErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: err_msg,
                            };
                            let _ = app_clone.emit("irc_mode_error", err_payload);
                        }
                        Command::Response(Response::ERR_BADCHANNELKEY, ref args) => {
                            let channel = args
                                .iter()
                                .find(|a| a.starts_with('#') || a.starts_with('&'))
                                .cloned()
                                .unwrap_or_else(|| args.get(1).cloned().unwrap_or_default());
                            let reason = args
                                .last()
                                .cloned()
                                .unwrap_or_else(|| "Cannot join channel (+k)".to_string());

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Cannot join channel {}: {}", channel, reason), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcBadChannelKeyEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: reason,
                            };
                            let _ = app_clone.emit("irc_bad_channel_key", err_payload);
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "475" => {
                            let channel = args
                                .iter()
                                .find(|a| a.starts_with('#') || a.starts_with('&'))
                                .cloned()
                                .unwrap_or_else(|| args.get(1).cloned().unwrap_or_default());
                            let reason = args
                                .last()
                                .cloned()
                                .unwrap_or_else(|| "Cannot join channel (+k)".to_string());

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Cannot join channel {}: {}", channel, reason), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcBadChannelKeyEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: reason,
                            };
                            let _ = app_clone.emit("irc_bad_channel_key", err_payload);
                        }
                        Command::Response(Response::ERR_INVITEONLYCHAN, ref args) => {
                            let channel = args
                                .iter()
                                .find(|a| a.starts_with('#') || a.starts_with('&'))
                                .cloned()
                                .unwrap_or_else(|| args.get(1).cloned().unwrap_or_default());
                            let reason = args
                                .last()
                                .cloned()
                                .unwrap_or_else(|| "Cannot join channel (+i)".to_string());

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Cannot join channel {}: {}", channel, reason), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcInviteOnlyEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: reason,
                            };
                            let _ = app_clone.emit("irc_invite_only", err_payload);
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "473" => {
                            let channel = args
                                .iter()
                                .find(|a| a.starts_with('#') || a.starts_with('&'))
                                .cloned()
                                .unwrap_or_else(|| args.get(1).cloned().unwrap_or_default());
                            let reason = args
                                .last()
                                .cloned()
                                .unwrap_or_else(|| "Cannot join channel (+i)".to_string());

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Cannot join channel {}: {}", channel, reason), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let err_payload = IrcInviteOnlyEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: reason,
                            };
                            let _ = app_clone.emit("irc_invite_only", err_payload);
                        }
                        Command::Response(Response::ERR_NOPRIVILEGES, ref args) => {
                            let reason = args.get(1).cloned().unwrap_or_else(|| "Permission Denied".to_string());
                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Permission Denied: {}", reason), "".to_string());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let mode_err_payload = IrcModeErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel: "".to_string(),
                                error: format!("Permission Denied: {}", reason),
                            };
                            let _ = app_clone.emit("irc_mode_error", mode_err_payload);
                        }
                        Command::Response(Response::ERR_NOCHANMODES, ref args) => {
                            let channel = args.get(1).cloned().unwrap_or_default();
                            let reason = args.get(2).cloned().unwrap_or_else(|| "Channel doesn't support modes".to_string());
                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Cannot set mode on {}: {}", channel, reason), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let mode_err_payload = IrcModeErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: reason,
                            };
                            let _ = app_clone.emit("irc_mode_error", mode_err_payload);
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "477" => {
                            let channel = args.get(1).cloned().unwrap_or_default();
                            let reason = args.get(2).cloned().unwrap_or_else(|| "Channel doesn't support modes".to_string());
                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Cannot set mode on {}: {}", channel, reason), channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let mode_err_payload = IrcModeErrorEvent {
                                server_id: stream_server_id.clone(),
                                channel,
                                error: reason,
                            };
                            let _ = app_clone.emit("irc_mode_error", mode_err_payload);
                        }
                        Command::Response(Response::ERR_NOSUCHNICK, ref args) => {
                            let target = args.get(1).cloned().unwrap_or_default();
                            let reason = args.get(2).cloned().unwrap_or_else(|| "No such nick".to_string());
                            let sender_name = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_else(|| "You".to_string());
                            let _ = remove_last_log_line_internal(&app_clone, &log_state_clone, &stream_server_id, &target, &sender_name).await;

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Error: Cannot send message to {}: {}", target, reason), target);
                            let _ = app_clone.emit("irc_message", msg_payload);
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "401" => {
                            let target = args.get(1).cloned().unwrap_or_default();
                            let reason = args.get(2).cloned().unwrap_or_else(|| "No such nick".to_string());
                            let sender_name = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_else(|| "You".to_string());
                            let _ = remove_last_log_line_internal(&app_clone, &log_state_clone, &stream_server_id, &target, &sender_name).await;

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Error: Cannot send message to {}: {}", target, reason), target);
                            let _ = app_clone.emit("irc_message", msg_payload);
                        }
                        Command::Response(Response::RPL_TOPIC, ref args) => {
                            if args.len() >= 3 {
                                let channel = &args[1];
                                let topic = &args[2];
                                let payload = IrcTopicEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: channel.to_string(),
                                    topic: topic.to_string(),
                                    set_by: None,
                                };
                                let _ = app_clone.emit("irc_topic_event", payload);
                            }
                        }
                        Command::TOPIC(ref channel, ref topic_opt) => {
                            let topic_text = topic_opt.as_deref().unwrap_or("");
                            let sender_name = message.prefix.as_ref().map(|source| match source {
                                Prefix::Nickname(nick, _, _) => nick.clone(),
                                Prefix::ServerName(name) => name.clone(),
                            });

                            let payload = IrcTopicEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                topic: topic_text.to_string(),
                                set_by: sender_name.clone(),
                            };
                            let _ = app_clone.emit("irc_topic_event", payload);

                            if let Some(ref sender) = sender_name {
                                let sys_content = if topic_text.is_empty() {
                                    format!("{} cleared the topic", sender)
                                } else {
                                    format!("{} changed the topic to: {}", sender, topic_text)
                                };
                                log_system_line(&app_clone, &log_state_clone, &stream_server_id, channel, &sys_content).await;
                                let msg_payload = IrcMessage::system(
                                    stream_server_id.clone(),
                                    sender.clone(),
                                    sys_content,
                                    channel.clone(),
                                );
                                let _ = app_clone.emit("irc_message", msg_payload);
                            }
                        }
                        Command::Response(Response::RPL_CHANNELMODEIS, ref args) => {
                            if args.len() >= 3 {
                                let channel = &args[1];
                                let modes_str = args[2..].join(" ");
                                let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Channel {} modes: {}", channel, modes_str), channel.to_string());
                                let _ = app_clone.emit("irc_message", msg_payload);

                                let mode_payload = IrcModeEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: channel.to_string(),
                                    modes: modes_str,
                                    set_by: None,
                                    is_full_listing: Some(true),
                                };
                                let _ = app_clone.emit("irc_mode_event", mode_payload);
                            }
                        }
                        Command::KICK(ref channel, ref target, ref comment_opt) => {
                            let sender_name = message.prefix.as_ref().map(|source| match source {
                                Prefix::Nickname(nick, _, _) => nick.clone(),
                                Prefix::ServerName(name) => name.clone(),
                            }).unwrap_or_else(|| "Server".to_string());

                            let reason = comment_opt.as_deref().unwrap_or("");
                            let sys_content = if reason.is_empty() {
                                format!("{} was kicked from {} by {}", target, channel, sender_name)
                            } else {
                                format!("{} was kicked from {} by {} ({})", target, channel, sender_name, reason)
                            };
                            log_system_line(&app_clone, &log_state_clone, &stream_server_id, channel, &sys_content).await;

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), sender_name, sys_content, channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let payload_users = IrcUserEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                users: vec![target.clone()],
                                event_type: "PART".to_string(),
                            };
                            let _ = app_clone.emit("irc_user_event", payload_users);

                            // Keep QUIT routing accurate: a kicked user is no longer in this channel
                            let cm_key = format!("{}\x00{}", stream_server_id, channel.to_lowercase());
                            if let Some(set) = channel_members_clone.lock().await.get_mut(&cm_key) {
                                set.remove(&target.to_lowercase());
                            }
                        }
                        Command::ChannelMODE(ref channel, ref modes) => {
                            let sender_name = message.prefix.as_ref().map(|source| match source {
                                Prefix::Nickname(nick, _, _) => nick.clone(),
                                Prefix::ServerName(name) => name.clone(),
                            }).unwrap_or_else(|| "Server".to_string());

                            let modes_str = modes
                                .iter()
                                .map(|m| m.to_string())
                                .collect::<Vec<_>>()
                                .join(" ");

                            let sys_text = if modes_str.is_empty() {
                                format!("Query mode for {}", channel)
                            } else {
                                format!("{} set mode: {} {}", sender_name, channel, modes_str)
                            };

                            log_system_line(&app_clone, &log_state_clone, &stream_server_id, channel, &sys_text).await;

                            let msg_payload = IrcMessage::system(
                                stream_server_id.clone(),
                                sender_name.clone(),
                                sys_text,
                                channel.clone(),
                            );
                            let _ = app_clone.emit("irc_message", msg_payload);

                            let mode_payload = IrcModeEvent {
                                server_id: stream_server_id.clone(),
                                channel: channel.clone(),
                                modes: modes_str,
                                set_by: Some(sender_name),
                                is_full_listing: Some(false),
                            };
                            let _ = app_clone.emit("irc_mode_event", mode_payload);
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "MODE" => {
                            let sender_name = message.prefix.as_ref().map(|source| match source {
                                Prefix::Nickname(nick, _, _) => nick.clone(),
                                Prefix::ServerName(name) => name.clone(),
                            }).unwrap_or_else(|| "Server".to_string());

                            if let Some(target) = args.get(0) {
                                let modes_str = args.iter().skip(1).cloned().collect::<Vec<_>>().join(" ");
                                let sys_text = if modes_str.is_empty() {
                                    format!("Query mode for {}", target)
                                } else {
                                    format!("{} set mode: {} {}", sender_name, target, modes_str)
                                };
                                if target.starts_with('#') || target.starts_with('&') {
                                    log_system_line(&app_clone, &log_state_clone, &stream_server_id, target, &sys_text).await;
                                }

                                let msg_payload = IrcMessage::system(
                                    stream_server_id.clone(),
                                    sender_name.clone(),
                                    sys_text,
                                    target.clone(),
                                );
                                let _ = app_clone.emit("irc_message", msg_payload);

                                let mode_payload = IrcModeEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: target.clone(),
                                    modes: modes_str,
                                    set_by: Some(sender_name),
                                    is_full_listing: Some(false),
                                };
                                let _ = app_clone.emit("irc_mode_event", mode_payload);
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "324" => {
                            if args.len() >= 3 {
                                let channel = &args[1];
                                let modes_str = args[2..].join(" ");
                                let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Channel {} modes: {}", channel, modes_str), channel.to_string());
                                let _ = app_clone.emit("irc_message", msg_payload);

                                let mode_payload = IrcModeEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: channel.to_string(),
                                    modes: modes_str,
                                    set_by: None,
                                    is_full_listing: Some(true),
                                };
                                let _ = app_clone.emit("irc_mode_event", mode_payload);
                            }
                        }
                        Command::Response(Response::RPL_INVITING, ref args) => {
                            if args.len() >= 3 {
                                let target_user = &args[1];
                                let channel = &args[2];
                                let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Invited {} to {}", target_user, channel), channel.to_string());
                                let _ = app_clone.emit("irc_message", msg_payload);
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "341" => {
                            if args.len() >= 3 {
                                let target_user = &args[1];
                                let channel = &args[2];
                                let msg_payload = IrcMessage::system(stream_server_id.clone(), "System".to_string(), format!("Invited {} to {}", target_user, channel), channel.to_string());
                                let _ = app_clone.emit("irc_message", msg_payload);
                            }
                        }
                        Command::INVITE(ref target, ref channel) => {
                            let sender_name = message.prefix.as_ref().map(|source| match source {
                                Prefix::Nickname(nick, _, _) => nick.clone(),
                                Prefix::ServerName(name) => name.clone(),
                            }).unwrap_or_else(|| "Server".to_string());

                            let sys_content = format!("{} invited {} to join {}", sender_name, target, channel);
                            if channel.starts_with('#') || channel.starts_with('&') {
                                log_system_line(&app_clone, &log_state_clone, &stream_server_id, channel, &sys_content).await;
                            }

                            let msg_payload = IrcMessage::system(stream_server_id.clone(), sender_name.clone(), sys_content, channel.clone());
                            let _ = app_clone.emit("irc_message", msg_payload);

                            // invite-notify also delivers invites sent to *other* users; only
                            // an invite addressed to us should raise the pending-invite prompt.
                            let invited_is_us = nicknames_clone
                                .lock()
                                .await
                                .get(&stream_server_id)
                                .map_or(true, |own| own.eq_ignore_ascii_case(target));
                            if invited_is_us {
                                let invite_payload = IrcInvitedEvent {
                                    server_id: stream_server_id.clone(),
                                    channel: channel.clone(),
                                    inviter: sender_name,
                                };
                                let _ = app_clone.emit("irc_invited", invite_payload);
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd.eq_ignore_ascii_case("CHGHOST") => {
                            // :nick!old@oldhost CHGHOST newuser newhost
                            if let (Some(Prefix::Nickname(nick, _, _)), Some(new_user), Some(new_host)) =
                                (message.prefix.as_ref(), args.get(0), args.get(1))
                            {
                                emit_user_host(&app_clone, &stream_server_id, nick, new_user, new_host, None);
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd.eq_ignore_ascii_case("SETNAME") => {
                            // :nick!user@host SETNAME :new realname
                            if let (Some(Prefix::Nickname(nick, user, host)), Some(realname)) =
                                (message.prefix.as_ref(), args.get(0))
                            {
                                let realname = Some(realname.trim().to_string()).filter(|r| !r.is_empty());
                                emit_user_host(&app_clone, &stream_server_id, nick, user, host, realname);
                            }
                        }
                        Command::Response(Response::RPL_ISUPPORT, ref args) => {
                            apply_isupport(&app_clone, &server_caps_clone, &stream_server_id, args).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "005" => {
                            apply_isupport(&app_clone, &server_caps_clone, &stream_server_id, args).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd.eq_ignore_ascii_case("REDACT") => {
                            // :nick!user@host REDACT <target> <msgid> [:reason]
                            if let (Some(Prefix::Nickname(nick, _, _)), Some(target), Some(msgid)) =
                                (message.prefix.as_ref(), args.get(0), args.get(1))
                            {
                                let is_self_sender = nicknames_clone
                                    .lock()
                                    .await
                                    .get(&stream_server_id)
                                    .is_some_and(|n| n.eq_ignore_ascii_case(nick));
                                let log_target = log_target_for(target, nick, is_self_sender);
                                // The redactor may be an op, not the author, so match any sender.
                                if let Err(error) = rewrite_log_message(
                                    &app_clone,
                                    &log_state_clone,
                                    &stream_server_id,
                                    &log_target,
                                    msgid,
                                    None,
                                    None,
                                )
                                .await
                                {
                                    log::error!("Failed to remove redacted message from log: {}", error);
                                }
                                let _ = app_clone.emit(
                                    "irc_message_redact",
                                    IrcMessageRedactEvent {
                                        server_id: stream_server_id.clone(),
                                        channel: log_target,
                                        sender: nick.clone(),
                                        msgid: msgid.clone(),
                                    },
                                );
                            }
                        }
                        Command::Raw(ref cmd, _) if cmd.eq_ignore_ascii_case("ACCOUNT") => {
                            // account-notify: negotiated so servers send it; no UI for accounts.
                        }
                        Command::NICK(ref new_nick) => {
                            if let Some(source) = message.prefix {
                                let sender_name = match source {
                                    Prefix::Nickname(nick, _, _) => nick,
                                    Prefix::ServerName(name) => name,
                                };
                                let sys_content = format!("{} is now known as {}", sender_name, new_nick);
                                let sender_lower = sender_name.to_lowercase();
                                let new_lower = new_nick.to_lowercase();
                                let prefix = format!("{}\x00", stream_server_id);
                                let mut nick_channels: Vec<String> = Vec::new();
                                {
                                    let mut cm = channel_members_clone.lock().await;
                                    for (key, set) in cm.iter_mut() {
                                        if key.starts_with(&prefix) {
                                            if set.remove(&sender_lower) {
                                                set.insert(new_lower.clone());
                                                nick_channels.push(key[prefix.len()..].to_string());
                                            }
                                        }
                                    }
                                }
                                for chan in &nick_channels {
                                    log_system_line(&app_clone, &log_state_clone, &stream_server_id, chan, &sys_content).await;
                                }
                                let msg_payload = IrcMessage::system(
                                    stream_server_id.clone(),
                                    sender_name.clone(),
                                    format!("{} is now known as {}", sender_name, new_nick),
                                    "".to_string(),
                                );
                                let _ = app_clone.emit("irc_message", msg_payload);

                                let nick_change_payload = IrcNickChangeEvent {
                                    server_id: stream_server_id.clone(),
                                    old_nick: sender_name.clone(),
                                    new_nick: new_nick.clone(),
                                };
                                let _ = app_clone.emit("irc_nick_change", nick_change_payload);

                                let mut nicks = nicknames_clone.lock().await;
                                let is_own = nicks
                                    .get(&stream_server_id)
                                    .map_or(false, |own_nick| own_nick.eq_ignore_ascii_case(&sender_name));
                                if is_own {
                                    nicks.insert(stream_server_id.clone(), new_nick.clone());
                                }
                            }
                        }
                        Command::Response(Response::RPL_MOTDSTART, _) => {
                            motd_buffer.clear();
                        }
                        Command::Raw(ref cmd, _) if cmd == "375" => {
                            motd_buffer.clear();
                        }
                        Command::Response(Response::RPL_MOTD, ref args) => {
                            if let Some(text) = args.get(1).or_else(|| args.last()) {
                                let clean_text = text.strip_prefix(":- ").or_else(|| text.strip_prefix("- ")).unwrap_or(text);
                                motd_buffer.push(clean_text.to_string());
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "372" => {
                            if let Some(text) = args.get(1).or_else(|| args.last()) {
                                let clean_text = text.strip_prefix(":- ").or_else(|| text.strip_prefix("- ")).unwrap_or(text);
                                motd_buffer.push(clean_text.to_string());
                            }
                        }
                        Command::Response(Response::RPL_ENDOFMOTD, _) => {
                            let payload = IrcMotdEvent {
                                server_id: stream_server_id.clone(),
                                motd: motd_buffer.clone(),
                            };
                            let _ = app_clone.emit("irc_motd_event", payload);
                        }
                        Command::Raw(ref cmd, _) if cmd == "376" => {
                            let payload = IrcMotdEvent {
                                server_id: stream_server_id.clone(),
                                motd: motd_buffer.clone(),
                            };
                            let _ = app_clone.emit("irc_motd_event", payload);
                        }
                        Command::Response(Response::ERR_NOMOTD, _) => {
                            motd_buffer.clear();
                            let payload = IrcMotdEvent {
                                server_id: stream_server_id.clone(),
                                motd: Vec::new(),
                            };
                            let _ = app_clone.emit("irc_motd_event", payload);
                        }
                        Command::Raw(ref cmd, _) if cmd == "422" => {
                            motd_buffer.clear();
                            let payload = IrcMotdEvent {
                                server_id: stream_server_id.clone(),
                                motd: Vec::new(),
                            };
                            let _ = app_clone.emit("irc_motd_event", payload);
                        }
                        Command::Response(Response::RPL_NOWAWAY, ref _args) => {
                            let own_nick = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_default();
                            let _ = app_clone.emit(
                                "irc_away_event",
                                IrcAwayEvent {
                                    server_id: stream_server_id.clone(),
                                    nick: own_nick,
                                    away: true,
                                    reason: None,
                                },
                            );
                        }
                        Command::Response(Response::RPL_UNAWAY, ref _args) => {
                            let own_nick = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_default();
                            let _ = app_clone.emit(
                                "irc_away_event",
                                IrcAwayEvent {
                                    server_id: stream_server_id.clone(),
                                    nick: own_nick,
                                    away: false,
                                    reason: None,
                                },
                            );
                        }
                        Command::Response(Response::RPL_AWAY, ref args) => {
                            if args.len() >= 2 {
                                let nick = args[1].clone();
                                let reason = args.get(2).cloned();
                                let _ = app_clone.emit(
                                    "irc_away_event",
                                    IrcAwayEvent {
                                        server_id: stream_server_id.clone(),
                                        nick,
                                        away: true,
                                        reason,
                                    },
                                );
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "301" => {
                            if args.len() >= 2 {
                                let nick = args[1].clone();
                                let reason = args.get(2).cloned();
                                let _ = app_clone.emit(
                                    "irc_away_event",
                                    IrcAwayEvent {
                                        server_id: stream_server_id.clone(),
                                        nick,
                                        away: true,
                                        reason,
                                    },
                                );
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "305" => {
                            let own_nick = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_default();
                            let _ = app_clone.emit(
                                "irc_away_event",
                                IrcAwayEvent {
                                    server_id: stream_server_id.clone(),
                                    nick: own_nick,
                                    away: false,
                                    reason: None,
                                },
                            );
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "306" => {
                            let own_nick = nicknames_clone.lock().await.get(&stream_server_id).cloned().unwrap_or_default();
                            let _ = app_clone.emit(
                                "irc_away_event",
                                IrcAwayEvent {
                                    server_id: stream_server_id.clone(),
                                    nick: own_nick,
                                    away: true,
                                    reason: None,
                                },
                            );
                        }
                        Command::Response(Response::RPL_WHOREPLY, ref args) => {
                            if args.len() >= 6 {
                                let nick = &args[5];
                                let user = args.get(2).map(|s| s.as_str()).unwrap_or("");
                                let host = args.get(3).map(|s| s.as_str()).unwrap_or("");
                                let realname = args.get(7).map(|r| r.trim_start_matches("0 ").trim().to_string()).filter(|r| !r.is_empty());
                                emit_user_host(&app_clone, &stream_server_id, nick, user, host, realname);
                            }
                            if args.len() >= 7 {
                                let nick = args[5].clone();
                                let flags = &args[6];
                                let is_away = flags.contains('G');
                                let _ = app_clone.emit(
                                    "irc_away_event",
                                    IrcAwayEvent {
                                        server_id: stream_server_id.clone(),
                                        nick,
                                        away: is_away,
                                        reason: None,
                                    },
                                );
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "352" => {
                            if args.len() >= 6 {
                                let nick = &args[5];
                                let user = args.get(2).map(|s| s.as_str()).unwrap_or("");
                                let host = args.get(3).map(|s| s.as_str()).unwrap_or("");
                                let realname = args.get(7).map(|r| r.trim_start_matches("0 ").trim().to_string()).filter(|r| !r.is_empty());
                                emit_user_host(&app_clone, &stream_server_id, nick, user, host, realname);
                            }
                            if args.len() >= 7 {
                                let nick = args[5].clone();
                                let flags = &args[6];
                                let is_away = flags.contains('G');
                                let _ = app_clone.emit(
                                    "irc_away_event",
                                    IrcAwayEvent {
                                        server_id: stream_server_id.clone(),
                                        nick,
                                        away: is_away,
                                        reason: None,
                                    },
                                );
                            }
                        }
                        Command::AWAY(ref reason_opt) => {
                            if let Some(source) = message.prefix {
                                let sender_name = match source {
                                    Prefix::Nickname(nick, _, _) => nick,
                                    Prefix::ServerName(name) => name,
                                };
                                let is_away = reason_opt.as_ref().map_or(false, |r| !r.trim().is_empty());
                                log::info!("IRC [{}] AWAY event for nick={} away={} reason={:?}", stream_server_id, sender_name, is_away, reason_opt);
                                let _ = app_clone.emit(
                                    "irc_away_event",
                                    IrcAwayEvent {
                                        server_id: stream_server_id.clone(),
                                        nick: sender_name,
                                        away: is_away,
                                        reason: reason_opt.clone(),
                                    },
                                );
                            }
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "AWAY" => {
                            if let Some(source) = message.prefix {
                                let sender_name = match source {
                                    Prefix::Nickname(nick, _, _) => nick,
                                    Prefix::ServerName(name) => name,
                                };
                                let is_away = !args.is_empty() && !args[0].trim().is_empty();
                                let reason = if is_away { args.first().cloned() } else { None };
                                log::info!("IRC [{}] AWAY raw event for nick={} away={} reason={:?}", stream_server_id, sender_name, is_away, reason);
                                let _ = app_clone.emit(
                                    "irc_away_event",
                                    IrcAwayEvent {
                                        server_id: stream_server_id.clone(),
                                        nick: sender_name,
                                        away: is_away,
                                        reason,
                                    },
                                );
                            }
                        }
                        Command::Response(Response::ERR_BANNEDFROMCHAN, ref args) => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Cannot join channel (+b) - You are banned".to_string());
                            let err_text = format!("Cannot join channel {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "474" => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Cannot join channel (+b) - You are banned".to_string());
                            let err_text = format!("Cannot join channel {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Response(Response::ERR_CHANNELISFULL, ref args) => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Cannot join channel (+l) - Channel is full".to_string());
                            let err_text = format!("Cannot join channel {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "471" => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Cannot join channel (+l) - Channel is full".to_string());
                            let err_text = format!("Cannot join channel {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Response(Response::ERR_NICKNAMEINUSE, ref args) => {
                            let nick = args.get(1).cloned().unwrap_or_else(|| "Nickname".to_string());
                            let reason = args.last().cloned().unwrap_or_else(|| "Nickname is already in use".to_string());
                            let err_text = format!("Nickname '{}': {}", nick, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "433" => {
                            let nick = args.get(1).cloned().unwrap_or_else(|| "Nickname".to_string());
                            let reason = args.last().cloned().unwrap_or_else(|| "Nickname is already in use".to_string());
                            let err_text = format!("Nickname '{}': {}", nick, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &err_text).await;
                        }
                        Command::Response(Response::ERR_ERRONEOUSNICKNAME, ref args) => {
                            let nick = args.get(1).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Erroneous Nickname".to_string());
                            let err_text = format!("Erroneous nickname '{}': {}", nick, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "432" => {
                            let nick = args.get(1).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Erroneous Nickname".to_string());
                            let err_text = format!("Erroneous nickname '{}': {}", nick, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &err_text).await;
                        }
                        Command::Response(Response::ERR_NOTONCHANNEL, ref args) => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "You're not on that channel".to_string());
                            let err_text = format!("{}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "442" => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "You're not on that channel".to_string());
                            let err_text = format!("{}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Response(Response::ERR_USERNOTINCHANNEL, ref args) => {
                            let target = args.get(1).cloned().unwrap_or_default();
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "They aren't on that channel".to_string());
                            let err_text = format!("{} on {}: {}", target, channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "441" => {
                            let target = args.get(1).cloned().unwrap_or_default();
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "They aren't on that channel".to_string());
                            let err_text = format!("{} on {}: {}", target, channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Response(Response::ERR_UNKNOWNCOMMAND, ref args) => {
                            let cmd_name = args.get(1).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Unknown command".to_string());
                            let err_text = format!("{}: {}", reason, cmd_name);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "421" => {
                            let cmd_name = args.get(1).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "Unknown command".to_string());
                            let err_text = format!("{}: {}", reason, cmd_name);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &err_text).await;
                        }
                        Command::Response(Response::ERR_NOTREGISTERED, ref args) => {
                            let reason = args.last().cloned().unwrap_or_else(|| "You have not registered".to_string());
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &reason).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "451" => {
                            let reason = args.last().cloned().unwrap_or_else(|| "You have not registered".to_string());
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &reason).await;
                        }
                        Command::Response(Response::ERR_PASSWDMISMATCH, ref args) => {
                            let reason = args.last().cloned().unwrap_or_else(|| "Password incorrect".to_string());
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &format!("Authentication error: {}", reason)).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "464" => {
                            let reason = args.last().cloned().unwrap_or_else(|| "Password incorrect".to_string());
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &format!("Authentication error: {}", reason)).await;
                        }
                        Command::Response(Response::ERR_TOOMANYCHANNELS, ref args) => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "You have joined too many channels".to_string());
                            let err_text = format!("Cannot join {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "405" => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "You have joined too many channels".to_string());
                            let err_text = format!("Cannot join {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Response(Response::ERR_NOSUCHCHANNEL, ref args) => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "No such channel".to_string());
                            let err_text = format!("Cannot join {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd == "403" => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let reason = args.last().cloned().unwrap_or_else(|| "No such channel".to_string());
                            let err_text = format!("Cannot join {}: {}", channel, reason);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &err_text).await;
                        }
                        Command::WALLOPS(ref content) => {
                            let sys_text = format!("-[Wallops]- {}", content);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, "", &sys_text).await;
                        }
                        Command::Response(ref resp, ref args) if resp.is_error() => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let text = if args.len() > 1 {
                                args.iter().skip(1).cloned().collect::<Vec<_>>().join(" ")
                            } else {
                                args.join(" ")
                            };
                            let sys_text = format!("-[Error {:?}]- {}", resp, text);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &sys_text).await;
                        }
                        Command::Raw(ref cmd, ref args) if cmd.parse::<u16>().ok().map_or(false, |c| c >= 400 && c <= 599) => {
                            let channel = args.iter().find(|a| a.starts_with('#') || a.starts_with('&')).cloned().unwrap_or_default();
                            let text = if args.len() > 1 {
                                args.iter().skip(1).cloned().collect::<Vec<_>>().join(" ")
                            } else {
                                args.join(" ")
                            };
                            let sys_text = format!("-[Error {}]- {}", cmd, text);
                            emit_and_log_system_message(&app_clone, &log_state_clone, &stream_server_id, &channel, &sys_text).await;
                        }
                        Command::Response(..) | Command::Raw(..) => {
                            let (code, args) = match &message.command {
                                Command::Response(resp, args) => (*resp as u16, args),
                                Command::Raw(cmd, args) => (cmd.parse::<u16>().unwrap_or(0), args),
                                _ => continue,
                            };
                            let Some(nick) = args.get(1) else { continue };
                            let last = args.last().cloned().unwrap_or_default();
                            let arg = |i: usize| args.get(i).cloned().unwrap_or_default();
                            let entries = whois_buffer.entry(nick.to_ascii_lowercase()).or_default();
                            match code {
                                311 => {
                                    entries.push(("user".into(), format!("{}@{}", arg(2), arg(3))));
                                    entries.push(("realname".into(), last));
                                }
                                312 => entries.push(("server".into(), format!("{} ({})", arg(2), last))),
                                313 => entries.push(("operator".into(), last)),
                                301 => entries.push(("away".into(), last)),
                                317 => {
                                    entries.push(("idle".into(), arg(2)));
                                    if args.len() > 4 {
                                        entries.push(("signon".into(), arg(3)));
                                    }
                                }
                                319 => entries.push(("channels".into(), last)),
                                330 => entries.push(("account".into(), arg(2))),
                                335 => entries.push(("bot".into(), last)),
                                378 => entries.push(("host".into(), last)),
                                379 => entries.push(("modes".into(), last)),
                                671 => entries.push(("secure".into(), last)),
                                318 => {
                                    let entries = whois_buffer.remove(&nick.to_ascii_lowercase()).unwrap_or_default();
                                    let _ = app_clone.emit(
                                        "irc_whois",
                                        IrcWhoisEvent { server_id: stream_server_id.clone(), nick: nick.clone(), entries },
                                    );
                                }
                                _ => {
                                    // Not a WHOIS numeric: do not keep an empty entry for it.
                                    if entries.is_empty() {
                                        whois_buffer.remove(&nick.to_ascii_lowercase());
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Err(e) => {
                    let err_msg = e.to_string();
                    log::error!("IRC [{}] Stream error: {}", stream_server_id, err_msg);
                    last_error = Some(err_msg.clone());
                    let _ = app_clone.emit(
                        "irc_status",
                        IrcStatusEvent {
                            server_id: stream_server_id.clone(),
                            connected: false,
                            error: Some(err_msg),
                        },
                    );
                    senders_clone.lock().await.remove(&stream_server_id);
                    nicknames_clone.lock().await.remove(&stream_server_id);
                    server_caps_clone.lock().await.remove(&stream_server_id);
                    break;
                }
            }
        }

        log::warn!("IRC [{}] Stream closed!", stream_server_id);
        senders_clone.lock().await.remove(&stream_server_id);
        nicknames_clone.lock().await.remove(&stream_server_id);
        server_caps_clone.lock().await.remove(&stream_server_id);
        close_server_logs(&log_state_clone, &stream_server_id).await;
        let final_error = last_error.unwrap_or_else(|| "Stream closed".to_string());
        let _ = app_clone.emit(
            "irc_status",
            IrcStatusEvent {
                server_id: stream_server_id,
                connected: false,
                error: Some(final_error),
            },
        );

        // Keep client alive in task scope
        let _ = client;
    });

    log::info!("IRC connection setup complete for server {}", server_id);
    Ok(())
}

#[tauri::command]
async fn send_message(
    app: AppHandle,
    state: State<'_, IrcState>,
    log_state: State<'_, LogState>,
    server_id: String,
    channel: String,
    message: String,
    reply_to_msgid: Option<String>,
    reply_nick: Option<String>,
    reply_preview: Option<String>,
    reply_parent_offset: Option<u64>,
    local_id: Option<String>,
    reply_mode: Option<String>,
) -> Result<(), String> {
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let has_reply_tags = state
            .server_caps
            .lock()
            .await
            .get(&server_id)
            .map(|caps| {
                caps.contains("message-tags")
                    || caps.contains("draft/reply")
                    || caps.contains("reply")
            })
            .unwrap_or(false);
        let tag_name = state
            .server_caps
            .lock()
            .await
            .get(&server_id)
            .map(|caps| {
                if caps.contains("reply") && !caps.contains("draft/reply") {
                    "+reply"
                } else {
                    "+draft/reply"
                }
            })
            .unwrap_or("+draft/reply");
        let sender_name = state
            .nicknames
            .lock()
            .await
            .get(&server_id)
            .cloned()
            .unwrap_or_else(|| "You".to_string());
        let reply_msgid = reply_to_msgid
            .as_ref()
            .map(|value| value.trim())
            .filter(|value| !value.is_empty());

        let reply_mode_str = reply_mode.as_deref().unwrap_or("auto");
        let has_reply_intent = reply_msgid.is_some() || reply_nick.is_some() || reply_preview.is_some();
        let should_send_tags = if !has_reply_intent {
            false
        } else {
            match reply_mode_str {
                "modern" => has_reply_tags && reply_msgid.is_some(),
                "legacy" => false,
                "hybrid" => has_reply_tags && reply_msgid.is_some(),
                _ => has_reply_tags && reply_msgid.is_some(), // "auto"
            }
        };
        let should_send_compat_body = if !has_reply_intent {
            false
        } else {
            match reply_mode_str {
                "modern" => false,
                "legacy" => reply_nick.is_some() || reply_preview.is_some(),
                "hybrid" => reply_nick.is_some() || reply_preview.is_some(),
                _ => (!has_reply_tags || reply_msgid.is_none()) && (reply_nick.is_some() || reply_preview.is_some()), // "auto" fallback
            }
        };

        let tag_bytes = if should_send_tags {
            reply_msgid
                .map(|msgid| format!("@{tag_name}={msgid} ").len())
                .unwrap_or(0)
        } else {
            0
        };
        let budget = reply_body_budget(&sender_name, &channel, tag_bytes);
        let wire_message = if should_send_compat_body {
            format_compat_reply(
                reply_nick.as_deref(),
                reply_preview.as_deref(),
                &message,
                budget,
            )
        } else {
            message.clone()
        };

        let send_result = if should_send_tags {
            if let Some(msgid) = reply_msgid {
                match Message::with_tags(
                    Some(vec![Tag(
                        tag_name.to_string(),
                        Some(msgid.to_string()),
                    )]),
                    None,
                    "PRIVMSG",
                    vec![&channel, &wire_message],
                ) {
                    Ok(tagged) => sender.send(tagged),
                    Err(error) => {
                        log::warn!(
                            "Failed to build tagged reply PRIVMSG, falling back: {}",
                            error
                        );
                        sender.send_privmsg(&channel, &wire_message)
                    }
                }
            } else {
                sender.send_privmsg(&channel, &wire_message)
            }
        } else {
            sender.send_privmsg(&channel, &wire_message)
        };

        if let Err(e) = send_result {
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            state.nicknames.lock().await.remove(&server_id);
            state.server_caps.lock().await.remove(&server_id);
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: false,
                    error: Some(e.to_string()),
                },
            );
            return Err(e.to_string());
        }
        push_raw(&state.raw_log, &server_id, "tx", &format!("PRIVMSG {} :{}", channel, wire_message)).await;
        state.recent_sent_messages.lock().await.push(RecentSentMessage {
            server_id: server_id.clone(),
            target: channel.clone(),
            content: wire_message,
            timestamp: std::time::Instant::now(),
            local_id: local_id.clone(),
        });
        if let Err(error) = append_log_line(
            &app,
            &log_state,
            &server_id,
            &channel,
            &sender_name,
            &message,
            Some(LogLineMeta {
                m: None,
                r: reply_to_msgid
                    .as_ref()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
                rn: reply_nick
                    .as_ref()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
                rp: reply_preview
                    .as_ref()
                    .map(|value| value.trim().to_string())
                    .filter(|value| !value.is_empty()),
                ro: reply_parent_offset,
                e: None,
                i: local_id.filter(|value| !value.trim().is_empty()),
                reserve_msgid: true,
            }),
        )
        .await
        {
            log::error!("Failed to log outgoing IRC message: {}", error);
        }
        Ok(())
    } else {
        Err(format!("Not connected to server {}", server_id))
    }
}

/// Which message-modification features this connection negotiated.
#[derive(Serialize)]
struct MessageCaps {
    edit: bool,
    redact: bool,
}

/// Sends an IRCv3 message edit: `@+draft/edit=<msgid> PRIVMSG <target> :<new text>`.
#[tauri::command]
async fn edit_message(
    app: AppHandle,
    state: State<'_, IrcState>,
    log_state: State<'_, LogState>,
    server_id: String,
    channel: String,
    msgid: String,
    message: String,
) -> Result<(), String> {
    let msgid = msgid.trim().to_string();
    if msgid.is_empty() {
        return Err("Message has no msgid".to_string());
    }
    if message.trim().is_empty() {
        return Err("Edited message is empty".to_string());
    }
    let (edit_supported, _) = message_caps_for(state.server_caps.lock().await.get(&server_id));
    if !edit_supported {
        return Err("Server does not support message editing".to_string());
    }
    let own_nick = state.nicknames.lock().await.get(&server_id).cloned();

    let senders = state.senders.lock().await;
    let Some(sender) = senders.get(&server_id) else {
        return Err(format!("Not connected to server {}", server_id));
    };
    let tagged = Message::with_tags(
        Some(vec![Tag("+draft/edit".to_string(), Some(msgid.clone()))]),
        None,
        "PRIVMSG",
        vec![&channel, &message],
    )
    .map_err(|e| format!("Failed to build edit message: {e}"))?;
    sender
        .send(tagged)
        .map_err(|e| format!("Failed to send edit: {e}"))?;
    drop(senders);

    if let Some(nick) = own_nick {
        let _ = rewrite_log_message(
            &app,
            &log_state,
            &server_id,
            &channel,
            &msgid,
            Some(&nick),
            Some(&message),
        )
        .await;
    }
    Ok(())
}

/// Deletes a message for everyone: `REDACT <target> <msgid> [:reason]`.
#[tauri::command]
async fn redact_message(
    app: AppHandle,
    state: State<'_, IrcState>,
    log_state: State<'_, LogState>,
    server_id: String,
    channel: String,
    msgid: String,
    reason: Option<String>,
) -> Result<(), String> {
    let msgid = msgid.trim().to_string();
    if msgid.is_empty() {
        return Err("Message has no msgid".to_string());
    }
    let supports_redact = state
        .server_caps
        .lock()
        .await
        .get(&server_id)
        .is_some_and(|caps| caps.contains("draft/message-redaction"));
    if !supports_redact {
        return Err("Server does not support message redaction".to_string());
    }

    let senders = state.senders.lock().await;
    let Some(sender) = senders.get(&server_id) else {
        return Err(format!("Not connected to server {}", server_id));
    };
    let mut args = vec![channel.clone(), msgid.clone()];
    if let Some(reason) = reason.filter(|r| !r.trim().is_empty()) {
        args.push(reason);
    }
    sender
        .send(Command::Raw("REDACT".to_string(), args))
        .map_err(|e| format!("Failed to send REDACT: {e}"))?;
    drop(senders);

    let _ = rewrite_log_message(&app, &log_state, &server_id, &channel, &msgid, None, None).await;
    Ok(())
}

#[tauri::command]
async fn get_message_caps(
    state: State<'_, IrcState>,
    server_id: String,
) -> Result<MessageCaps, String> {
    let caps = state.server_caps.lock().await;
    let (edit, redact) = message_caps_for(caps.get(&server_id));
    Ok(MessageCaps { edit, redact })
}

#[tauri::command]
async fn join_channel(
    app: AppHandle,
    state: State<'_, IrcState>,
    server_id: String,
    channel: String,
    password: Option<String>,
) -> Result<(), String> {
    log::info!(
        "join_channel called for server: {}, channel: {}, key: {:?}",
        server_id,
        channel,
        password
    );
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_channel = if channel.starts_with('#') {
            channel
        } else {
            format!("#{}", channel)
        };
        let key = password.filter(|p| !p.trim().is_empty());
        log::info!("Sending JOIN {} with key {:?}", formatted_channel, key);
        let res = if let Some(k) = key {
            sender.send(Command::JOIN(formatted_channel, Some(k), None))
        } else {
            sender.send_join(&formatted_channel)
        };
        if let Err(e) = res {
            log::error!("Error sending JOIN: {}", e);
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: false,
                    error: Some(e.to_string()),
                },
            );
            return Err(e.to_string());
        }
        Ok(())
    } else {
        log::error!("Not connected to server {}", server_id);
        Err(format!("Not connected to server {}", server_id))
    }
}

#[tauri::command]
async fn set_channel_key(
    app: AppHandle,
    state: State<'_, IrcState>,
    server_id: String,
    channel: String,
    key: Option<String>,
) -> Result<(), String> {
    log::info!(
        "set_channel_key called for server: {}, channel: {}, key: {:?}",
        server_id,
        channel,
        key
    );
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_channel = if channel.starts_with('#') {
            channel
        } else {
            format!("#{}", channel)
        };
        let key_clean = key.filter(|k| !k.trim().is_empty());
        let mode_cmd = match key_clean {
            Some(k) => Command::Raw("MODE".to_string(), vec![formatted_channel, "+k".to_string(), k]),
            None => Command::Raw("MODE".to_string(), vec![formatted_channel, "-k".to_string(), "*".to_string()]),
        };
        if let Err(e) = sender.send(mode_cmd) {
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: false,
                    error: Some(e.to_string()),
                },
            );
            return Err(e.to_string());
        }
        Ok(())
    } else {
        Err(format!("Not connected to server {}", server_id))
    }
}

#[tauri::command]
async fn send_mode(
    app: AppHandle,
    state: State<'_, IrcState>,
    server_id: String,
    target: String,
    mode: Option<String>,
    params: Option<Vec<String>>,
) -> Result<(), String> {
    log::info!(
        "send_mode called for server: {}, target: {}, mode: {:?}, params: {:?}",
        server_id,
        target,
        mode,
        params
    );
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_target = if target.starts_with('#') || target.starts_with('&') {
            target
        } else {
            format!("#{}", target)
        };
        let mut raw_args = vec![formatted_target];
        if let Some(m) = mode {
            if !m.trim().is_empty() {
                raw_args.push(m);
            }
        }
        if let Some(p_list) = params {
            for p in p_list {
                if !p.trim().is_empty() {
                    raw_args.push(p);
                }
            }
        }
        let mode_cmd = Command::Raw("MODE".to_string(), raw_args);
        if let Err(e) = sender.send(mode_cmd) {
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: false,
                    error: Some(e.to_string()),
                },
            );
            return Err(e.to_string());
        }
        Ok(())
    } else {
        Err(format!("Not connected to server {}", server_id))
    }
}

#[tauri::command]
async fn part_channel(
    app: AppHandle,
    state: State<'_, IrcState>,
    server_id: String,
    channel: String,
) -> Result<(), String> {
    log::info!(
        "part_channel called for server: {}, channel: {}",
        server_id,
        channel
    );
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_channel = if channel.starts_with('#') {
            channel
        } else {
            format!("#{}", channel)
        };
        log::info!("Sending PART {}", formatted_channel);
        if let Err(e) = sender.send(Command::PART(formatted_channel, None)) {
            log::error!("Error sending PART: {}", e);
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: false,
                    error: Some(e.to_string()),
                },
            );
            return Err(e.to_string());
        }
        Ok(())
    } else {
        log::error!("Not connected to server {}", server_id);
        Err(format!("Not connected to server {}", server_id))
    }
}

#[tauri::command]
async fn request_channel_list(state: State<'_, IrcState>, server_id: String) -> Result<(), String> {
    let senders = state.senders.lock().await;
    let sender = senders.get(&server_id).ok_or_else(|| "Not connected to this server".to_string())?;
    sender
        .send(Command::Raw("LIST".to_string(), vec![]))
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_channel_topic(
    app: AppHandle,
    state: State<'_, IrcState>,
    server_id: String,
    channel: String,
    topic: String,
) -> Result<(), String> {
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_channel = if channel.starts_with('#') {
            channel
        } else {
            format!("#{}", channel)
        };
        if let Err(e) = sender.send_topic(&formatted_channel, &topic) {
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            let _ = app.emit("irc_status", IrcStatusEvent {
                server_id: server_id.clone(),
                connected: false,
                error: Some(e.to_string()),
            });
            return Err(e.to_string());
        }
        Ok(())
    } else {
        Err(format!("Not connected to server {}", server_id))
    }
}

#[tauri::command]
async fn disconnect_irc(
    app: AppHandle,
    state: State<'_, IrcState>,
    log_state: State<'_, LogState>,
    server_id: String,
) -> Result<(), String> {
    let mut senders = state.senders.lock().await;
    if let Some(sender) = senders.remove(&server_id) {
        let message = state.quit_message.lock().await.clone();
        let _ = sender.send_quit(if message.trim().is_empty() { "Client disconnected" } else { message.trim() });
    }
    state.nicknames.lock().await.remove(&server_id);
    state.server_caps.lock().await.remove(&server_id);
    close_server_logs(&log_state, &server_id).await;
    let _ = app.emit(
        "irc_status",
        IrcStatusEvent {
            server_id: server_id.clone(),
            connected: false,
            error: None,
        },
    );
    Ok(())
}

/// True when `key` has not fired within `window`, and marks it as fired now. Used to keep the same request
/// (NAMES, WHO of one channel) from being sent over and over by clicks, joins and retries.
fn cooldown_ok(key: String, window: std::time::Duration) -> bool {
    static COOLDOWNS: std::sync::OnceLock<std::sync::Mutex<HashMap<String, std::time::Instant>>> = std::sync::OnceLock::new();
    let mut map = COOLDOWNS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    if map.len() > 256 {
        map.retain(|_, at| now.duration_since(*at) < std::time::Duration::from_secs(60));
    }
    match map.get(&key) {
        Some(at) if now.duration_since(*at) < window => false,
        _ => {
            map.insert(key, now);
            true
        }
    }
}

#[tauri::command]
async fn refresh_channel_names(
    state: State<'_, IrcState>,
    server_id: String,
    channel: String,
) -> Result<(), String> {
    log::info!("refresh_channel_names called for server: {}, channel: {}", server_id, channel);
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_channel = if channel.starts_with('#') || channel.starts_with('&') {
            channel
        } else {
            format!("#{}", channel)
        };
        // Clicking a channel back and forth, a join and the safety nets all ask for the same roster: once per 3 s is enough.
        if !cooldown_ok(format!("names|{server_id}|{}", formatted_channel.to_ascii_lowercase()), std::time::Duration::from_secs(3)) {
            return Ok(());
        }
        let _ = sender.send(Command::Raw("NAMES".to_string(), vec![formatted_channel]));
        Ok(())
    } else {
        Err(format!("Not connected to server {}", server_id))
    }
}

/// Largest image the proxy will download.
const MAX_PROXY_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Loopback, private, link-local and unspecified addresses: chat links must not reach into the local network.
fn is_local_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local() || v4.is_unspecified(),
        std::net::IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
                || v6.to_ipv4_mapped().is_some_and(|v4| is_local_ip(std::net::IpAddr::V4(v4)))
        }
    }
}

/// Only public http(s) hosts: rejects other schemes, `localhost` and addresses that resolve to the local network.
async fn check_public_http_url(url: &str) -> Result<reqwest::Url, String> {
    let parsed = reqwest::Url::parse(url.trim()).map_err(|e| e.to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http and https images can be loaded".to_string());
    }
    let host = parsed.host_str().ok_or("Missing host")?.trim_matches(['[', ']']).to_string();
    let port = parsed.port_or_known_default().unwrap_or(80);
    let local_name = host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".localhost");
    let addresses: Vec<std::net::SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|e| e.to_string())?
        .collect();
    if local_name || addresses.is_empty() || addresses.iter().any(|addr| is_local_ip(addr.ip())) {
        return Err("Refusing to load an image from a local address".to_string());
    }
    Ok(parsed)
}

/// Fetches a remote image URL via the Rust backend and returns it as a base64 data URL.
/// This bypasses Cross-Origin-Resource-Policy (CORP) and Referer-based hotlink restrictions
/// that block image loading in the Tauri WebView. Only public hosts, at most 10 MB, 15 seconds.
/// shortcut: the address is checked before the request, so a DNS answer that changes in between
/// (rebinding) is not caught; redirects are re-checked, which covers the common case.
#[tauri::command]
async fn fetch_image_proxy(url: String) -> Result<String, String> {
    log::info!("fetch_image_proxy fetching: {}", url);
    check_public_http_url(&url).await?;
    let client = reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36")
        .timeout(std::time::Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| e.to_string())?;

    let mut target = url.trim().to_string();
    let mut response = None;
    for _ in 0..5 {
        check_public_http_url(&target).await?;
        let reply = client
            .get(&target)
            .header("Referer", "https://boards.4chan.org/")
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if reply.status().is_redirection() {
            let next = reply
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or("Redirect without a location")?;
            target = reqwest::Url::parse(&target).and_then(|base| base.join(next)).map_err(|e| e.to_string())?.to_string();
            continue;
        }
        response = Some(reply);
        break;
    }
    let mut response = response.ok_or("Too many redirects")?;

    if !response.status().is_success() {
        return Err(format!("Bad HTTP status: {}", response.status()));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/jpeg")
        .to_string();
    if !content_type.starts_with("image/") {
        return Err(format!("Not an image: {}", content_type));
    }
    if response.content_length().is_some_and(|len| len > MAX_PROXY_IMAGE_BYTES as u64) {
        return Err("Image is too large".to_string());
    }

    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > MAX_PROXY_IMAGE_BYTES {
            return Err("Image is too large".to_string());
        }
        bytes.extend_from_slice(&chunk);
    }

    let encoded = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:{};base64,{}", content_type, encoded))
}

#[tauri::command]
async fn send_invite(
    app: AppHandle,
    state: State<'_, IrcState>,
    server_id: String,
    channel: String,
    nickname: String,
) -> Result<(), String> {
    log::info!(
        "send_invite called for server: {}, channel: {}, nickname: {}",
        server_id,
        channel,
        nickname
    );
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let formatted_channel = if channel.starts_with('#') || channel.starts_with('&') {
            channel
        } else {
            format!("#{}", channel)
        };
        log::info!("Sending INVITE {} to {}", nickname, formatted_channel);
        if let Err(e) = sender.send(Command::INVITE(nickname, formatted_channel)) {
            log::error!("Error sending INVITE: {}", e);
            drop(senders);
            state.senders.lock().await.remove(&server_id);
            let _ = app.emit(
                "irc_status",
                IrcStatusEvent {
                    server_id: server_id.clone(),
                    connected: false,
                    error: Some(e.to_string()),
                },
            );
            return Err(e.to_string());
        }
        Ok(())
    } else {
        log::error!("Not connected to server {}", server_id);
        Err(format!("Not connected to server {}", server_id))
    }
}

#[tauri::command]
async fn send_away(
    state: State<'_, IrcState>,
    server_id: String,
    reason: Option<String>,
) -> Result<(), String> {
    log::info!("send_away called for server: {}, reason: {:?}", server_id, reason);
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        let res = match reason {
            Some(ref r) if !r.trim().is_empty() => {
                let formatted_reason = if r.trim().starts_with(':') {
                    r.trim().to_string()
                } else {
                    format!(":{}", r.trim())
                };
                sender.send(Command::Raw("AWAY".to_string(), vec![formatted_reason]))
            }
            _ => sender.send(Command::Raw("AWAY".to_string(), vec![])),
        };
        if let Err(e) = res {
            log::error!("Error sending AWAY: {}", e);
            return Err(e.to_string());
        }
        Ok(())
    } else {
        log::error!("Not connected to server {}", server_id);
        Err(format!("Not connected to server {}", server_id))
    }
}

/// Label of the native webview that shows a link inside the preview modal.
const LINK_PREVIEW_LABEL: &str = "link-preview";

/// Shows a chat link in a native child webview placed over the preview modal's content area.
///
/// The webview shows remote content: capabilities are scoped to the local `main` page so the remote
/// page cannot call app commands, it is private (no shared cookies), and it may only navigate to
/// http(s). Coordinates are logical pixels relative to the window's content area.
/// Blocks requests the filter rules match inside the WebView2 link preview.
#[cfg(windows)]
unsafe fn install_ad_blocker(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
    env: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Environment,
    rules: std::sync::Arc<ad_filter::FilterRules>,
) -> windows::core::Result<()> {
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
    use webview2_com::{take_pwstr, WebResourceRequestedEventHandler};
    use windows::core::{HSTRING, PWSTR};

    let webview = controller.CoreWebView2()?;
    webview.AddWebResourceRequestedFilter(&HSTRING::from("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
    let env = env.clone();
    let mut token: i64 = 0;
    webview.add_WebResourceRequested(
        &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else {
                return Ok(());
            };
            let mut uri = PWSTR::null();
            args.Request()?.Uri(&mut uri)?;
            if rules.blocks_url(&take_pwstr(uri)) {
                let blocked = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::from(""))?;
                args.SetResponse(&blocked)?;
            }
            Ok(())
        })),
        &mut token,
    )
}

/// Filter rules shared by every preview; the first use downloads or reads the cached lists.
#[cfg(desktop)]
static AD_RULES: tokio::sync::OnceCell<std::sync::Arc<ad_filter::FilterRules>> = tokio::sync::OnceCell::const_new();

#[cfg(desktop)]
async fn ad_rules(app: &AppHandle) -> std::sync::Arc<ad_filter::FilterRules> {
    AD_RULES
        .get_or_init(|| async {
            let dir = app.path().app_cache_dir().unwrap_or_else(|_| std::env::temp_dir());
            std::sync::Arc::new(ad_filter::load(&dir).await)
        })
        .await
        .clone()
}

#[tauri::command]
async fn link_preview_open(
    app: AppHandle,
    url: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    block_ads: bool,
) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri::webview::WebviewBuilder;
        use tauri::{LogicalPosition, LogicalSize, WebviewUrl};

        let parsed = tauri::Url::parse(url.trim()).map_err(|e| e.to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("Only http and https links can be previewed".to_string());
        }
        let position = LogicalPosition::new(x, y);
        let size = LogicalSize::new(width.max(1.0), height.max(1.0));

        if let Some(existing) = app.get_webview(LINK_PREVIEW_LABEL) {
            existing.set_position(position).map_err(|e| e.to_string())?;
            existing.set_size(size).map_err(|e| e.to_string())?;
            existing.navigate(parsed).map_err(|e| e.to_string())?;
            let _ = existing.show();
            return Ok(());
        }

        let window = app
            .get_window("main")
            .ok_or_else(|| "Main window not found".to_string())?;
        let rules = if block_ads { Some(ad_rules(&app).await) } else { None };
        let mut builder = WebviewBuilder::new(LINK_PREVIEW_LABEL, WebviewUrl::External(parsed))
            .incognito(true)
            .on_navigation(|target| matches!(target.scheme(), "http" | "https"));
        if let Some(rules) = &rules {
            builder = builder.initialization_script_for_all_frames(rules.hiding_script());
        }
        window
            .add_child(builder, position, size)
            .map_err(|e| e.to_string())?;
        #[cfg(windows)]
        if let Some(rules) = rules {
            if let Some(preview) = app.get_webview(LINK_PREVIEW_LABEL) {
                preview
                    .with_webview(move |wv| {
                        if let Err(e) = unsafe { install_ad_blocker(&wv.controller(), &wv.environment(), rules) } {
                            log::warn!("Could not enable the ad blocker for the link preview: {e}");
                        }
                    })
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(())
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, url, x, y, width, height, block_ads);
        Err("Link preview is only available on desktop".to_string())
    }
}

/// Moves/resizes the preview webview to follow its modal (window resize, open animation).
#[tauri::command]
async fn link_preview_bounds(
    app: AppHandle,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    #[cfg(desktop)]
    {
        use tauri::{LogicalPosition, LogicalSize};
        if let Some(webview) = app.get_webview(LINK_PREVIEW_LABEL) {
            webview
                .set_position(LogicalPosition::new(x, y))
                .map_err(|e| e.to_string())?;
            webview
                .set_size(LogicalSize::new(width.max(1.0), height.max(1.0)))
                .map_err(|e| e.to_string())?;
        }
    }
    #[cfg(not(desktop))]
    {
        let _ = (app, x, y, width, height);
    }
    Ok(())
}

/// Removes the preview webview when its modal closes.
#[tauri::command]
async fn link_preview_close(app: AppHandle) -> Result<(), String> {
    // `Webview::close` exists on desktop only; elsewhere it would resolve to futures' `SinkExt::close`.
    #[cfg(desktop)]
    if let Some(webview) = app.get_webview(LINK_PREVIEW_LABEL) {
        webview.close().map_err(|e| e.to_string())?;
    }
    #[cfg(not(desktop))]
    let _ = app;
    Ok(())
}

#[tauri::command]
fn toggle_devtools(window: tauri::WebviewWindow) {
    if window.is_devtools_open() {
        window.close_devtools();
    } else {
        window.open_devtools();
    }
}

/// Set on a second Luna started with F8 in a debug build; its value is that instance's test nick.
const TEST_INSTANCE_ENV: &str = "LUNA_TEST_INSTANCE";

/// The "announce Luna" setting. Off means Luna stays silent to everyone, also to a CTCP VERSION request.
static LUNA_HANDSHAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[tauri::command]
fn set_luna_handshake(enabled: bool) {
    LUNA_HANDSHAKE.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

/// Nick of this process when it is a test instance, `None` for a normal Luna.
#[tauri::command]
fn test_instance_nick() -> Option<String> {
    std::env::var(TEST_INSTANCE_ENV).ok()
}

/// Debug builds only: starts a second Luna process with its own WebView data folder (so its
/// settings and servers are separate) and a fresh test nick. The frontend connects it to the test server.
#[tauri::command]
fn spawn_test_instance() -> Result<String, String> {
    if !cfg!(debug_assertions) {
        return Err("Test instances exist only in debug builds".to_string());
    }
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() % 10_000)
        .unwrap_or(0);
    let nick = format!("LunaTest{n}");
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    std::process::Command::new(exe)
        .env(TEST_INSTANCE_ENV, &nick)
        .env("WEBVIEW2_USER_DATA_FOLDER", std::env::temp_dir().join(format!("luna-{nick}")))
        .spawn()
        .map_err(|e| format!("Failed to start a test instance: {e}"))?;
    Ok(nick)
}

/// Applies a Windows 11 backdrop material (Mica / Acrylic / Tabbed) to the main window, or
/// removes it with "none". Returns Err when the material is unsupported (e.g. Windows 10,
/// non-Windows platforms) so the frontend can fall back to plain CSS surfaces.
#[tauri::command]
fn set_window_material(
    window: tauri::WebviewWindow,
    material: String,
    dark: Option<bool>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        use window_vibrancy::{
            apply_acrylic, apply_mica, apply_tabbed, clear_acrylic, clear_mica, clear_tabbed,
        };

        // Only one material can be active; drop whatever was applied before.
        let _ = clear_mica(&window);
        let _ = clear_acrylic(&window);
        let _ = clear_tabbed(&window);

        match material.as_str() {
            "none" => Ok(()),
            "mica" => apply_mica(&window, dark).map_err(|e| e.to_string()),
            "tabbed" => apply_tabbed(&window, dark).map_err(|e| e.to_string()),
            // Slight tint so text stays readable over busy wallpapers.
            "acrylic" => {
                let tint = if dark.unwrap_or(true) {
                    (32, 32, 32, 120)
                } else {
                    (243, 243, 243, 120)
                };
                apply_acrylic(&window, Some(tint)).map_err(|e| e.to_string())
            }
            other => Err(format!("Unknown window material: {}", other)),
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (&window, &material, dark);
        Err("Window materials are only supported on Windows 11".to_string())
    }
}

/// Stores the D-Bus notification ID per tag, and reverse lookup for action clicks.
#[cfg(target_os = "linux")]
static TAG_TO_ID: std::sync::Mutex<Option<HashMap<String, u32>>> = std::sync::Mutex::new(None);
#[cfg(target_os = "linux")]
static ID_TO_TAG: std::sync::Mutex<Option<HashMap<u32, String>>> = std::sync::Mutex::new(None);

#[cfg(target_os = "linux")]
fn parse_gdbus_uint32(s: &str) -> Option<u32> {
    // gdbus output format: "(uint32 5,)\n"
    let inner = s.trim().trim_start_matches('(').trim_end_matches(')');
    let inner = inner.trim_end_matches(',').trim();
    let mut parts = inner.split_whitespace();
    if parts.next()? == "uint32" {
        parts.next()?.parse::<u32>().ok()
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn parse_action_invoked_id(line: &str) -> Option<u32> {
    if !line.contains("ActionInvoked") {
        return None;
    }
    if let Some(pos) = line.find("uint32") {
        let rest = &line[pos + 6..];
        let digits: String = rest
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<u32>().ok()
    } else {
        let digits: String = line
            .chars()
            .skip_while(|c| !c.is_ascii_digit())
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<u32>().ok()
    }
}

/// Send a system notification using D-Bus directly via `gdbus`.
/// Uses replaces_id to update notifications in-place, and action strings to handle clicks.
#[tauri::command]
async fn send_os_notification(title: String, body: String, tag: Option<String>) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        tauri::async_runtime::spawn_blocking(move || {
            let tag_str = tag.as_deref().unwrap_or("default");

            let replace_id: u32 = {
                let mut lock = TAG_TO_ID.lock().unwrap_or_else(|e| e.into_inner());
                let map = lock.get_or_insert_with(HashMap::new);
                map.get(tag_str).copied().unwrap_or(0)
            };

            let hints = format!("{{\"x-canonical-private-synchronous\": <\"{tag_str}\">, \"urgency\": <byte 1>}}");

            let output = std::process::Command::new("gdbus")
                .args([
                    "call", "--session",
                    "--dest=org.freedesktop.Notifications",
                    "--object-path=/org/freedesktop/Notifications",
                    "--method=org.freedesktop.Notifications.Notify",
                    "diIRC",
                    &replace_id.to_string(),
                    "",          // icon
                    &title,
                    &body,
                    "[\"default\", \"Open\"]", // actions
                    &hints,
                    "6000",      // timeout ms
                ])
                .output();

            if let Ok(out) = output {
                if out.status.success() {
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    if let Some(new_id) = parse_gdbus_uint32(&stdout) {
                        let mut lock_tag = TAG_TO_ID.lock().unwrap_or_else(|e| e.into_inner());
                        lock_tag.get_or_insert_with(HashMap::new).insert(tag_str.to_string(), new_id);

                        let mut lock_id = ID_TO_TAG.lock().unwrap_or_else(|e| e.into_inner());
                        lock_id.get_or_insert_with(HashMap::new).insert(new_id, tag_str.to_string());
                    }
                } else {
                    let _ = std::process::Command::new("notify-send")
                        .args(["--app-name=diIRC", "-t", "6000", "-u", "normal", "--", &title, &body])
                        .status();
                }
            }
        })
        .await
        .map_err(|e| format!("spawn_blocking failed: {e}"))?;

        return Ok(());
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (title, body, tag);
        Ok(())
    }
}

#[tauri::command]
async fn clear_os_notification(tag: String) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        tauri::async_runtime::spawn_blocking(move || {
            let id = {
                let mut lock_tag = TAG_TO_ID.lock().unwrap_or_else(|e| e.into_inner());
                let id_opt = lock_tag.get_or_insert_with(HashMap::new).remove(&tag);
                if let Some(notif_id) = id_opt {
                    let mut lock_id = ID_TO_TAG.lock().unwrap_or_else(|e| e.into_inner());
                    lock_id.get_or_insert_with(HashMap::new).remove(&notif_id);
                }
                id_opt
            };
            if let Some(notif_id) = id {
                let _ = std::process::Command::new("gdbus")
                    .args([
                        "call", "--session",
                        "--dest=org.freedesktop.Notifications",
                        "--object-path=/org/freedesktop/Notifications",
                        "--method=org.freedesktop.Notifications.CloseNotification",
                        &notif_id.to_string(),
                    ])
                    .status();
            }
        })
        .await
        .map_err(|e| format!("spawn_blocking failed: {e}"))?;
        return Ok(());
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = tag;
        Ok(())
    }
}

#[tauri::command]
async fn request_motd(
    state: State<'_, IrcState>,
    server_id: String,
) -> Result<(), String> {
    let senders = state.senders.lock().await;
    if let Some(sender) = senders.get(&server_id) {
        sender
            .send(Command::Raw("MOTD".to_string(), vec![]))
            .map_err(|e| e.to_string())
    } else {
        Err(format!("Not connected to server {}", server_id))
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct UpdateMetadata {
    rid: u32,
    current_version: String,
    version: String,
    date: Option<String>,
    body: Option<String>,
    raw_json: serde_json::Value,
}

#[tauri::command]
async fn check_app_update(
    webview: tauri::WebviewWindow,
    endpoint: Option<String>,
    pubkey: Option<String>,
    allow_any_version: Option<bool>,
) -> Result<Option<UpdateMetadata>, String> {
    use tauri_plugin_updater::UpdaterExt;
    use reqwest::Url;

    let mut builder = webview.updater_builder();
    if let Some(ep) = endpoint {
        let ep_clean = ep.trim();
        if !ep_clean.is_empty() {
            let url = Url::parse(ep_clean).map_err(|e| format!("Invalid update URL: {e}"))?;
            builder = builder.endpoints(vec![url]).map_err(|e| format!("Updater config error: {e}"))?;
        }
    }
    // Each update channel signs its releases with its own key.
    if let Some(key) = pubkey.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        builder = builder.pubkey(key);
    }
    // Switching channels may move to an older or sideways version (e.g. 0.3.5-skipahead.2 -> 0.3.5).
    if allow_any_version.unwrap_or(false) {
        builder = builder.version_comparator(|current, remote| remote.version != current);
    }

    let updater = builder.build().map_err(|e| format!("Failed to build updater: {e}"))?;
    let update_opt = updater.check().await.map_err(|e| format!("Failed to check for update: {e}"))?;

    if let Some(update) = update_opt {
        let date_str = update.date.as_ref().map(|d| d.to_string());
        let current_version = update.current_version.clone();
        let version = update.version.clone();
        let body = update.body.clone();
        let raw_json = update.raw_json.clone();
        let rid = webview.resources_table().add(update);

        Ok(Some(UpdateMetadata {
            rid: rid as u32,
            current_version,
            version,
            date: date_str,
            body,
            raw_json,
        }))
    } else {
        Ok(None)
    }
}

fn copy_dir_all(
    src: &std::path::Path,
    dst: &std::path::Path,
    skip_dir: &std::path::Path,
) -> std::io::Result<()> {
    if !dst.exists() {
        std::fs::create_dir_all(dst)?;
    }
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let path = entry.path();

        // Skip the root backups folder to prevent recursive self-copying
        if path == skip_dir {
            continue;
        }

        let file_type = entry.file_type()?;
        let dest_path = dst.join(entry.file_name());

        if file_type.is_dir() {
            copy_dir_all(&path, &dest_path, skip_dir)?;
        } else if file_type.is_file() {
            if let Some(parent) = dest_path.parent() {
                if !parent.exists() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            let _ = std::fs::copy(&path, &dest_path);
        }
    }
    Ok(())
}

#[tauri::command]
async fn create_app_backup(app: tauri::AppHandle) -> Result<String, String> {
    let app_dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve application data directory: {e}"))?;

    if !app_dir.exists() {
        return Ok("App directory does not exist, nothing to back up".to_string());
    }

    let backups_dir = app_dir.join("backups");
    let current_version = app.package_info().version.to_string();
    let timestamp = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let backup_target = backups_dir.join(format!("v{current_version}-{timestamp}"));

    tokio::task::spawn_blocking(move || {
        copy_dir_all(&app_dir, &backup_target, &backups_dir)
            .map_err(|e| format!("Failed to copy application files to backup: {e}"))?;
        Ok::<String, String>(backup_target.to_string_lossy().to_string())
    })
    .await
    .map_err(|e| format!("Join error during backup task: {e}"))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let context = tauri::generate_context!();
    #[cfg(desktop)]
    if handover::start_native(&context.config().identifier, &context.package_info().version) {
        return;
    }

    // The dependency graph enables both rustls providers (aws-lc-rs via irc's tokio-rustls,
    // ring via reqwest), so rustls refuses to guess and panics on the first TLS handshake.
    // Pick one explicitly before any connection is made. Ignoring the result is correct:
    // Err only means a provider was already installed.
    let _ = rustls::crypto::ring::default_provider().install_default();

    let builder = tauri::Builder::default();
    // The single-instance plugin must come first; it forwards irc:// links of a second launch to the deep-link plugin.
    #[cfg(desktop)]
    let builder = if std::env::var_os(TEST_INSTANCE_ENV).is_some() {
        // A test instance must run next to the real Luna, so it skips the single-instance lock.
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
    }
    .plugin(tauri_plugin_deep_link::init());
    builder
        .manage(IrcState {
            senders: Arc::new(Mutex::new(HashMap::new())),
            nicknames: Arc::new(Mutex::new(HashMap::new())),
            channel_members: Arc::new(Mutex::new(HashMap::new())),
            recent_sent_messages: Arc::new(Mutex::new(Vec::new())),
            server_caps: Arc::new(Mutex::new(HashMap::new())),
            ignore_list: Arc::new(Mutex::new(Vec::new())),
            quit_message: Arc::new(Mutex::new(String::new())),
            raw_log: Arc::new(Mutex::new(HashMap::new())),
        })
        .manage(LogState {
            writers: Arc::new(Mutex::new(HashMap::new())),
        })
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_fs::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_keep_alive::init())
        .invoke_handler(tauri::generate_handler![
            set_ignore_list,
            set_quit_message,
            get_raw_log,
            clear_raw_log,
            send_ctcp,
            send_luna_hello,
            send_whois,
            send_typing,
            link_preview_open,
            link_preview_bounds,
            link_preview_close,
            connect_irc,
            send_message,
            edit_message,
            redact_message,
            get_message_caps,
            load_log_tail,
            load_log_page,
            find_log_message_by_msgid,
            list_logged_conversations,
            delete_last_log_entry,
            search_log,
            disconnect_irc,
            join_channel,
            part_channel,
            set_channel_topic,
            request_channel_list,
            set_channel_key,
            send_mode,
            send_invite,
            refresh_channel_names,
            fetch_image_proxy,
            toggle_devtools,
            set_luna_handshake,
            extensions::ext_origin,
            extensions::ext_inspect,
            extensions::ext_install,
            extensions::ext_read_source,
            extensions::ext_inspect_source,
            extensions::ext_install_source,
            extensions::ext_list,
            extensions::ext_remove,
            extensions::ext_http,
            extensions::ext_probe_cert,
            test_instance_nick,
            spawn_test_instance,
            set_window_material,
            send_os_notification,
            clear_os_notification,
            request_motd,
            send_away,
            check_app_update,
            create_app_backup,
            handover::handover_read,
            handover::handover_done,
            handover::handover_same_server,
            handover::switch_to_native
        ])
        .setup(|app| {
            handover::remember_program(app.handle());
            if let Some(window) = app.get_webview_window("main") {
                #[cfg(desktop)]
                if let Some(icon) = app.default_window_icon() {
                    let _ = window.set_icon(icon.clone());
                }
                let _ = window.show();
                let _ = window.set_focus();
            }

            // Windows and macOS register the schemes at install time from tauri.conf.json; Linux AppImages need it at run time.
            #[cfg(target_os = "linux")]
            {
                use tauri_plugin_deep_link::DeepLinkExt;
                let _ = app.deep_link().register_all();
            }

            #[cfg(target_os = "linux")]
            {
                let app_handle = app.handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    use std::io::BufRead;
                    let child = std::process::Command::new("gdbus")
                        .args([
                            "monitor", "--session",
                            "--dest", "org.freedesktop.Notifications",
                            "--object-path", "/org/freedesktop/Notifications"
                        ])
                        .stdout(std::process::Stdio::piped())
                        .spawn();

                    if let Ok(mut child) = child {
                        if let Some(stdout) = child.stdout.take() {
                            let reader = std::io::BufReader::new(stdout);
                            for line_res in reader.lines() {
                                if let Ok(line) = line_res {
                                    if line.contains("ActionInvoked") {
                                        if let Some(id) = parse_action_invoked_id(&line) {
                                            let tag_opt = {
                                                let lock = ID_TO_TAG.lock().unwrap_or_else(|e| e.into_inner());
                                                lock.as_ref().and_then(|map| map.get(&id).cloned())
                                            };
                                            if let Some(tag) = tag_opt {
                                                if let Some(window) = app_handle.get_webview_window("main") {
                                                    let _ = window.unminimize();
                                                    let _ = window.show();
                                                    let _ = window.set_focus();
                                                }
                                                let _ = app_handle.emit("notification_clicked", tag);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let _ = child.wait();
                    }
                });
            }

            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            Ok(())
        })
        .run(context)
        .expect("error while running tauri application");
}

#[cfg(test)]
mod reply_compat_tests {
    use super::*;

    #[test]
    fn names_reply_keeps_every_nick_when_there_is_no_trailing_colon() {
        let args = vec![
            "me".into(),
            "=".into(),
            "#chan".into(),
            "@alice!a@host".into(),
            "bob!b@host".into(),
            "+carol".into(),
        ];
        assert_eq!(names_reply_channel(&args).as_deref(), Some("#chan"));
        let tokens = names_reply_tokens(&args);
        let nicks: Vec<String> = tokens
            .iter()
            .map(|token| parse_names_token(token).1)
            .collect();
        assert_eq!(nicks, vec!["alice", "bob", "carol"]);
    }

    #[test]
    fn names_reply_reads_a_single_trailing_list() {
        let args = vec![
            "me".into(),
            "=".into(),
            "#chan".into(),
            "@alice!a@host bob!b@host +carol".into(),
        ];
        let nicks: Vec<String> = names_reply_tokens(&args)
            .iter()
            .map(|token| parse_names_token(token).1)
            .collect();
        assert_eq!(nicks, vec!["alice", "bob", "carol"]);
    }

    #[test]
    fn format_and_strip_roundtrip() {
        let wire = format_compat_reply(
            Some("ben_vulpes"),
            Some("does it have naughty dog"),
            "nah this version",
            400,
        );
        assert_eq!(
            wire,
            format!(
                "ben_vulpes: <{COMPAT_QUOTE_STYLE_OPEN}does it have naughty dog{COMPAT_QUOTE_STYLE_CLOSE}> << nah this version"
            )
        );
        let (body, nick, preview) = strip_compat_reply(&wire);
        assert_eq!(body, "nah this version");
        assert_eq!(nick.as_deref(), Some("ben_vulpes"));
        assert_eq!(preview.as_deref(), Some("does it have naughty dog"));
    }

    #[test]
    fn clienttagdeny_semantics() {
        let deny = "*,-draft/typing,-typing,-draft/channel-context,-draft/reply";
        assert!(client_tag_denied(deny, "draft/edit"));
        assert!(!client_tag_denied(deny, "draft/reply"));
        assert!(!client_tag_denied("", "draft/edit"));
        assert!(client_tag_denied("draft/edit", "draft/edit"));
        assert!(!client_tag_denied("*,-draft/edit", "draft/edit"));
    }

    #[test]
    fn message_edit_requires_cap_and_allowed_tag() {
        let mut caps: HashSet<String> = ["message-tags", "echo-message"].iter().map(|s| s.to_string()).collect();
        assert_eq!(message_caps_for(Some(&caps)), (false, false));
        caps.insert("draft/message-edit".to_string());
        assert_eq!(message_caps_for(Some(&caps)), (true, false));
        caps.insert(EDIT_TAG_DENIED.to_string());
        assert_eq!(message_caps_for(Some(&caps)), (false, false));
        caps.insert("draft/message-redaction".to_string());
        assert_eq!(message_caps_for(Some(&caps)), (false, true));
        assert_eq!(message_caps_for(None), (false, false));
    }

    #[test]
    fn strip_accepts_plain_legacy_quote() {
        let (body, nick, preview) = strip_compat_reply(
            "ben_vulpes: <does it have naughty dog> << nah this version",
        );
        assert_eq!(body, "nah this version");
        assert_eq!(nick.as_deref(), Some("ben_vulpes"));
        assert_eq!(preview.as_deref(), Some("does it have naughty dog"));
    }

    #[test]
    fn rewrite_log_line_keeps_header_and_meta() {
        let line = "[2026-10-10 12:00:00] <alice> old text\u{001e}{\"m\":\"abc\",\"r\":\"parent\"}";
        let updated = rewrite_log_line_content(line, "new text").unwrap();
        assert!(updated.starts_with("[2026-10-10 12:00:00] <alice> new text\u{001e}"));
        let entry = parse_log_line(&updated).unwrap();
        assert_eq!(entry.content, "new text");
        assert_eq!(entry.msgid.as_deref(), Some("abc"));
        assert_eq!(entry.reply_to_msgid.as_deref(), Some("parent"));
        assert_eq!(entry.edited, Some(true));
    }

    #[test]
    fn rewrite_log_line_handles_line_without_meta() {
        let updated = rewrite_log_line_content("[2026-10-10 12:00:00] <bob> hi", "yo\nthere").unwrap();
        let entry = parse_log_line(&updated).unwrap();
        assert_eq!(entry.content, "yo there");
        assert_eq!(entry.edited, Some(true));
    }

    #[test]
    fn strip_leaves_classic_highlight() {
        let (body, nick, preview) = strip_compat_reply("trinque: nah this version");
        assert_eq!(body, "trinque: nah this version");
        assert!(nick.is_none());
        assert!(preview.is_none());
    }

    #[test]
    fn format_shrinks_preview_to_fit() {
        let long = "x".repeat(200);
        let wire = format_compat_reply(Some("nick"), Some(&long), "reply", 80);
        assert!(wire.len() <= 80);
        assert!(wire.starts_with("nick: "));
        assert!(wire.contains("reply"));
    }

    #[test]
    fn format_skips_slash_and_ctcp() {
        assert_eq!(
            format_compat_reply(Some("n"), Some("p"), "/me waves", 400),
            "/me waves"
        );
    }
}


#[cfg(test)]
mod startup_command_tests {
    use super::*;

    fn send(cmd: &str, params: &[&str]) -> Option<StartupStep> {
        Some(StartupStep::Send(
            cmd.to_string(),
            params.iter().map(|p| p.to_string()).collect(),
        ))
    }

    #[test]
    fn msg_and_service_aliases_become_privmsg() {
        assert_eq!(
            parse_startup_line("/msg NickServ IDENTIFY secret pass"),
            send("PRIVMSG", &["NickServ", "IDENTIFY secret pass"])
        );
        assert_eq!(parse_startup_line("/ns identify x"), send("PRIVMSG", &["NickServ", "identify x"]));
        assert_eq!(parse_startup_line("notice #a hi there"), send("NOTICE", &["#a", "hi there"]));
    }

    #[test]
    fn raw_lines_keep_the_trailing_parameter() {
        assert_eq!(parse_startup_line("/quote mode me +x"), send("MODE", &["me", "+x"]));
        assert_eq!(parse_startup_line("OPER admin pw"), send("OPER", &["admin", "pw"]));
        assert_eq!(parse_startup_line("AWAY :gone fishing"), send("AWAY", &["gone fishing"]));
    }

    #[test]
    fn wait_is_clamped_and_blank_lines_are_skipped() {
        assert_eq!(
            parse_startup_line("/wait 2.5"),
            Some(StartupStep::Wait(std::time::Duration::from_millis(2500)))
        );
        assert_eq!(
            parse_startup_line("/wait 999"),
            Some(StartupStep::Wait(std::time::Duration::from_secs(STARTUP_MAX_WAIT_SECS)))
        );
        assert_eq!(parse_startup_line("   "), None);
        assert_eq!(parse_startup_line("; comment"), None);
        assert_eq!(parse_startup_line("/msg onlytarget"), None);
    }
}

#[cfg(test)]
mod reaction_tests {
    use super::*;

    #[test]
    fn parses_add_and_remove() {
        assert_eq!(
            parse_reaction("+👍 Bob 1a2b3c4d"),
            Some((true, "👍".to_string(), "Bob".to_string(), "1a2b3c4d".to_string(), None))
        );
        assert_eq!(
            parse_reaction("-❤️ Bob ff"),
            Some((false, "❤️".to_string(), "Bob".to_string(), "ff".to_string(), None))
        );
    }

    #[test]
    fn parses_the_channel_a_reaction_belongs_to() {
        assert_eq!(
            parse_reaction("+👍 Bob 1a2b3c4d #general"),
            Some((true, "👍".to_string(), "Bob".to_string(), "1a2b3c4d".to_string(), Some("#general".to_string())))
        );
        assert_eq!(parse_reaction("+👍 Bob 1a2b3c4d general"), None);
    }

    #[test]
    fn rejects_malformed() {
        assert_eq!(parse_reaction("👍 Bob 1"), None);
        assert_eq!(parse_reaction("+ Bob 1"), None);
        assert_eq!(parse_reaction("+👍 Bob"), None);
        assert_eq!(parse_reaction("+👍 Bob 1 extra"), None);
    }
}

#[cfg(test)]
mod image_proxy_tests {
    use super::*;

    #[test]
    fn local_addresses_are_refused() {
        for ip in ["127.0.0.1", "10.1.2.3", "192.168.0.5", "172.16.0.1", "169.254.1.1", "0.0.0.0", "::1", "fe80::1", "fd00::1", "::ffff:127.0.0.1"] {
            assert!(is_local_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
            assert!(!is_local_ip(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn rejects_other_schemes_and_localhost() {
        tauri::async_runtime::block_on(async {
            assert!(check_public_http_url("file:///etc/passwd").await.is_err());
            assert!(check_public_http_url("http://localhost:8080/a.png").await.is_err());
            assert!(check_public_http_url("http://127.0.0.1/a.png").await.is_err());
        });
    }
}
