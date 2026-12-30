//! The interface. Sizes, colours and texts follow the React client (`src/components`, `src/locales`).

mod changelog;
mod channels;
mod composer;
mod features;
mod form;
mod message_menu;
mod markdown;
mod palette;
mod person;
mod quick;
mod search;
mod settings;

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::LazyLock;
use std::time::Instant;

use chrono::{NaiveDateTime, TimeDelta};
use iced::font::{Style, Weight};
use iced::widget::scrollable::{Direction, Rail, Scrollbar, Scroller};
use iced::widget::svg::Handle;
use iced::widget::{
    checkbox, column, container, hover, mouse_area, opaque, pane_grid, pick_list, PaneGrid, responsive, rich_text, row, scrollable, sensor, space, stack, svg,
    text, text_input, tooltip,
};
use iced::overlay::menu;
use iced::{border, color, mouse, padding, Background, Border, Center, Color, Element, Fill, FillPortion, Font, Length, Point, Settings, Shadow, Size, Theme};

use crate::alerts::{Alert, Channels, Rules, Scope, Tone};
use crate::bookmarks::Bookmark;
use crate::chat_text::ChatText;
use crate::label::Label;
use crate::composer::Compose;
use crate::link::{self, split_links};
use crate::media::{self, file_name, Content, Kind, Media, Page, Picture, State, Tweet, AVATAR, VIDEO};
use crate::model::{is_channel, Buffer, Line, SERVER};
use crate::picture::Show;
use crate::motion::{self, button, Paint, Shown};
use crate::repaint::{as_log, as_one_area};
use crate::servers::{Client, Colors, Motd, Names, Status};
use crate::{dates, events, update};
use crate::reactions;
use crate::channels::Do;
use crate::tiles;
use crate::drag::draggable;
use crate::reply::{self, Reply};
use crate::{App, Card, Link, Message, Offer, Over, Panel, Person, Prompt, Rule, Session, Viewer, FOUND_ID, LINES_ID, NEW_ID, PERSON_ID, PROMPT_ID};

pub use markdown::SPOILER;
use palette::colors;

/// The width of the list of users in a tile, and that of a tile wide enough for it.
const USERS_WIDTH: u32 = 180;
const WITH_USERS: f32 = 600.0;

const EMERALD: Color = color!(0x10b981);
const INDIGO: Color = color!(0x6366f1);
const INDIGO_DARK: Color = color!(0x4f46e5);
const ROSE: Color = color!(0xf43f5e);
const AMBER: Color = color!(0xf59e0b);
const NEW: Color = color!(0xf23f43);

const FONT: Font = if cfg!(windows) { Font::with_name("Segoe UI") } else { Font::DEFAULT };
const MEDIUM: Font = Font { weight: Weight::Medium, ..FONT };
const SEMIBOLD: Font = Font { weight: Weight::Semibold, ..FONT };
const BOLD: Font = Font { weight: Weight::Bold, ..FONT };
const ITALIC: Font = Font { style: Style::Italic, ..FONT };

/// Long links must break instead of leaving the window.
const WRAP: text::Wrapping = text::Wrapping::WordOrGlyph;
/// Chat lines use whole pixels: Iced leaves faint marks when it repaints areas that end halfway through one.
const LINE: text::LineHeight = text::LineHeight::Absolute(iced::Pixels(20.0));
const VISIBLE_MEMBERS: usize = 200;

macro_rules! icons {
    ($($name:ident = $file:literal;)*) => {
        $(const $name: &[u8] = include_bytes!(concat!("../assets/icons/", $file, ".svg"));)*
    };
}
icons! {
    ARROW_TO_END = "arrow-down-to-line";
    AT = "at-sign";
    BELL = "bell";
    CALENDAR = "calendar";
    BOLD_ICON = "bold";
    BELL_OFF = "bell-off";
    CHEVRON_DOWN = "chevron-down";
    CHEVRON_LEFT = "chevron-left";
    CHEVRON_RIGHT = "chevron-right";
    CLOCK = "clock";
    BOOKMARK = "bookmark";
    BOOKMARK_SOLID = "bookmark-solid";
    CODE = "code";
    CODE_BLOCK = "square-code";
    COMMAND = "command";
    COPY = "copy";
    DOWNLOAD = "download";
    EXTERNAL = "external-link";
    EYE = "eye";
    EYE_OFF = "eye-off";
    FILE = "file";
    FILE_JSON = "file-json";
    GITHUB = "github";
    GLOBE = "globe";
    HASH = "hash";
    HEADING = "heading";
    HISTORY = "history";
    HEART = "heart";
    HIGHLIGHTER = "highlighter";
    IMAGE = "image";
    IMAGE_PLUS = "image-plus";
    ITALIC_ICON = "italic";
    KEY = "key-square";
    KEYBOARD = "keyboard";
    LANGUAGES = "languages";
    LAYOUT = "layout-list";
    LINK = "link-2";
    LOCK = "lock";
    LOG_OUT = "log-out";
    KING = "chess-king";
    KNIGHT = "chess-knight";
    LIST = "list";
    LIST_NUMBERS = "list-ordered";
    MESSAGE = "message-square";
    MIC = "mic";
    MONITOR = "monitor";
    MOON = "moon";
    NEWEST = "arrow-down-wide-narrow";
    OLDEST = "arrow-up-narrow-wide";
    PALETTE = "palette";
    PENCIL = "pencil";
    SLIDERS = "sliders-horizontal";
    REFRESH = "refresh-cw";
    RESET = "rotate-ccw";
    SHIELD = "shield-check";
    SUN = "sun";
    TYPE = "type";
    UPLOAD = "upload";
    REPLY = "reply";
    ORBIT = "orbit";
    FORWARD = "forward";
    PUZZLE = "puzzle";
    SEND = "send";
    FOLDER = "folder";
    SHIELD_OFF = "shield-off";
    MIC_OFF = "mic-off";
    USER_PLUS = "user-plus";
    USER_CHECK = "user-check";
    INFO = "info";
    USER_X = "user-x";
    MORE = "more-horizontal";
    REPLIES = "message-circle";
    PANEL = "panel-left";
    PAPERCLIP = "paperclip";
    PLAY_SOLID = "play-solid";
    PLUS = "plus";
    QUEEN = "chess-queen";
    QUOTE = "quote";
    RADIO = "radio";
    SCROLL = "scroll-text";
    TILES = "layout-grid";
    SEARCH = "search";
    SERVERS = "server";
    SETTINGS = "settings";
    SMILE = "smile";
    SPARKLES = "sparkles";
    STRIKE = "strikethrough";
    TRASH = "trash";
    UNDERLINE = "underline";
    UNPLUG = "unplug";
    USER = "user";
    USERS = "users";
    VOLUME = "volume-2";
    X = "x";
    X_LOGO = "x-logo";
    ZAP = "zap";
}

/// Channel roles from the highest: status prefix, title, icon and its colour. The last one has no role.
const ROLES: [(char, &str, &str, &[u8], Color); 6] = [
    ('~', "Owners", "Właściciele", KEY, AMBER),
    ('&', "Admins", "Administratorzy", KING, INDIGO),
    ('@', "Operators", "Operatorzy", QUEEN, EMERALD),
    ('%', "Half-operators", "Pół-operatorzy", KNIGHT, color!(0x14b8a6)),
    ('+', "Voiced", "Voice", MIC, color!(0x3b82f6)),
    (' ', "Users", "Użytkownicy", USER, color!(0x808080)),
];

/// The place in `ROLES` of the highest role, if someone has any.
fn role_of(prefixes: &str) -> Option<usize> {
    ROLES[..ROLES.len() - 1].iter().position(|role| prefixes.starts_with(role.0))
}

/// What someone with each of these roles is called.
const ROLE_NAMES: [Both; ROLES.len() - 1] = [
    Both("Channel owner", "Właściciel kanału"),
    Both("Channel admin", "Administrator kanału"),
    Both("Channel operator", "Operator kanału"),
    Both("Half-operator", "Pół-operator"),
    Both("Voice", "Voice"),
];

static SYSTEM_POLISH: LazyLock<bool> = LazyLock::new(|| sys_locale::get_locale().is_some_and(|locale| locale.starts_with("pl")));

/// 0 for the language of the system, 1 for English and 2 for Polish.
static LANGUAGE: AtomicU8 = AtomicU8::new(0);

/// `polish` is None for the language of the system.
pub fn use_language(polish: Option<bool>) {
    LANGUAGE.store(polish.map_or(0, |polish| 1 + u8::from(polish)), Ordering::Relaxed);
}

pub fn polish() -> bool {
    match LANGUAGE.load(Ordering::Relaxed) {
        0 => *SYSTEM_POLISH,
        language => language == 2,
    }
}

/// Puts the chosen colours to use.
pub fn use_colors(colors: Colors, system_light: bool) {
    let light = colors == Colors::Light || (colors == Colors::System && system_light);
    palette::use_colors(light, colors == Colors::Oled);
}

/// Whether apps should use light colours. Iced cannot tell, as the window has a theme of its own.
#[cfg(windows)]
pub fn system_is_light() -> bool {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegGetValueW(root: isize, key: *const u16, name: *const u16, flags: u32, kind: *mut u32, data: *mut u32, size: *mut u32) -> i32;
    }
    const CURRENT_USER: isize = 0x8000_0001_u32 as i32 as isize;
    const NUMBER: u32 = 0x10;
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"), wide("AppsUseLightTheme"));
    let (mut value, mut size) = (0, 4);
    // SAFETY: the strings end with a zero, and the value has the size in bytes that is given.
    let failed = unsafe { RegGetValueW(CURRENT_USER, key.as_ptr(), name.as_ptr(), NUMBER, std::ptr::null_mut(), &mut value, &mut size) };
    failed == 0 && value == 1
}

#[cfg(not(windows))]
pub fn system_is_light() -> bool {
    let call = "call --session --timeout 1 --dest org.freedesktop.portal.Desktop --object-path /org/freedesktop/portal/desktop \
        --method org.freedesktop.portal.Settings.Read org.freedesktop.appearance color-scheme";
    // The answer looks like `(<<uint32 1>>,)`, where 1 is dark, 2 is light and 0 is no preference.
    let answer = std::process::Command::new("gdbus").args(call.split_whitespace()).output();
    answer.is_ok_and(|answer| String::from_utf8_lossy(&answer.stdout).contains("uint32 2"))
}

/// The same without holding up the window.
pub fn look_at_system() -> iced::Task<bool> {
    iced::Task::future(async { tokio::task::spawn_blocking(system_is_light).await.unwrap_or_default() })
}

/// The text in the chosen language.
pub fn t(en: &'static str, pl: &'static str) -> &'static str {
    if polish() {
        pl
    } else {
        en
    }
}

pub fn settings() -> Settings {
    Settings { default_font: FONT, default_text_size: 14.into(), ..Settings::default() }
}

pub fn theme(_: &App) -> Theme {
    Theme::custom(
        "Luna",
        iced::theme::Palette { background: colors().chat, text: colors().body, primary: INDIGO, success: EMERALD, warning: AMBER, danger: ROSE },
    )
}

impl App {
    pub fn view(&self) -> Element<'_, Message> {
        let shown = |panel| !self.hidden.contains(&panel);
        let session = self.sessions.get(self.active);
        let mut content = row![];
        if shown(Panel::Servers) || session.is_none() {
            content = content.push(self.rail());
        }
        if let Some(session) = session {
            let buffer = &session.model.buffers[&session.model.active];
            if shown(Panel::Channels) {
                content = content.push(self.sidebar(session));
            }
            let mut body = row![self.tiled_chats(session, buffer)];
            if let Some(window) = &self.search {
                body = body.push(search::results(window, session));
            } else if shown(Panel::Users) && !buffer.members.is_empty() && self.tiles.grid.len() == 1 {
                body = body.push(self.users(session, buffer, 240, true));
            }
            content = content.push(column![self.header(session, buffer), bar(Fill, 2, colors().edge, border::radius(0)), body]);
        }

        let mut layers = stack![content.width(Fill).height(Fill)];
        // Those that are not shown keep their place, or the windows above would appear again.
        layers = layers.push(self.card.as_ref().zip(session).map(|(card, session)| responsive(move |window| self.person_card(session, card, window))));
        layers = layers.push(self.person_menu.as_ref().zip(session).map(|(menu, session)| menu.view(self, session)));
        layers = layers.push(self.channel_menu.as_ref().zip(session).map(|(menu, session)| menu.view(session)));
        layers = layers.push(self.message_menu.as_ref().zip(session).map(|(menu, session)| menu.view(self, session)));
        layers = layers.push(session.filter(|_| self.menu).map(|session| {
            let left = if shown(Panel::Servers) { 80.0 } else { 8.0 };
            let menu = container(motion::unfold(opaque(server_menu(session)), false)).padding(padding::left(left).top(52));
            stack![mouse_area(space().width(Fill).height(Fill)).on_press(Message::Menu), menu]
        }));
        layers = layers.push(self.search.as_ref().zip(session).zip(self.search_popup()).map(|((window, session), popup)| {
            // The button of the user list stands next to the field.
            let has_users = !session.model.buffers[&session.model.active].members.is_empty();
            search::popup(window, popup, if has_users { 52.0 } else { 12.0 })
        }));
        layers = layers.push(self.tiles.lifted.as_ref().map(|lifted| self.lifted(lifted)));
        if let Some(form) = &self.form {
            layers = layers.push(sheet(form.view(self), session.is_some()));
            if form.closing {
                layers = layers.push(dialog(form.unsaved(), true));
            }
        } else if let (true, Some(session)) = (self.removing, session) {
            layers = layers.push(dialog(removal(session), true));
        } else if let Some(deleting) = &self.deleting {
            layers = layers.push(dialog(deleting.view(), true));
        } else if let Some(name) = &self.leaving {
            layers = layers.push(dialog(leaving(name), true));
        } else if let Some(window) = &self.settings {
            layers = layers.push(sheet(window.view(self), true));
            if window.resetting {
                layers = layers.push(dialog(settings::reset(), true));
            } else if let Some(link) = &self.link {
                layers = layers.push(dialog(link.view(), true));
            }
        } else if let Some(window) = &self.changelog {
            layers = layers.push(sheet(changelog::view(window, &self.client, &self.media, &self.revealed), true));
            if let Some(link) = &self.link {
                layers = layers.push(dialog(link.view(), true));
            } else if let Some(viewer) = &self.viewer {
                layers = layers.push(viewer.view());
            }
        } else if let Some(window) = &self.channel {
            layers = layers.push(dialog(window.view(self), true));
        } else if let Some(prompt) = &self.prompt {
            layers = layers.push(dialog(prompt.view(), true));
        } else if let Some(link) = &self.link {
            layers = layers.push(dialog(link.view(), true));
        } else if let Some(scope) = &self.scope {
            layers = layers.push(dialog(self.alert_settings(scope), true));
        } else if let Some(viewer) = &self.viewer {
            layers = layers.push(viewer.view());
        } else if self.shows_bookmarks {
            layers = layers.push(dialog(self.bookmark_list(), true));
        } else if let Some(whois) = session.and_then(|session| session.model.whois.as_ref()).filter(|_| self.whois) {
            layers = layers.push(dialog(whois.view(&self.client), true));
        } else if let Some(session) = session.filter(|session| session.motd_due) {
            layers = layers.push(dialog(self.motd(session), true));
        } else if let Some(offer) = &self.offer {
            layers = layers.push(dialog(offer.view(), !offer.installing));
        }
        if self.form.is_none() && self.settings.is_none() {
            if let Some(tab) = self.features {
                layers = layers.push(sheet(self.features(tab), true));
            } else if let (Some(forward), Some(session)) = (&self.forward, session) {
                layers = layers.push(dialog(features::forward(forward, session), true));
            }
        }
        if let Some(shown) = self.extensions.dialogs.front() {
            layers = layers.push(dialog(features::extension_dialog(shown), true));
        }
        if let Some(window) = &self.quick {
            layers = layers.push(framed(quick::view(window, self.quick_entries()), 0.0, true));
        }
        layers.into()
    }

    /// The bar with the servers on the left.
    fn rail(&self) -> Element<'_, Message> {
        let round = |image, label, action| tip(round_button(icon(image, 24.0, colors().muted), false, false).on_press_maybe(action), label);
        let add = tip(
            round_button(icon(PLUS, 25.0, EMERALD), false, false).on_press(Message::AddServer),
            t("Add a server", "Dodaj serwer"),
        );

        let mut servers = column![].spacing(12).padding(padding::top(10));
        for (index, session) in self.sessions.iter().enumerate() {
            let selected = index == self.active;
            let unread: usize = session.model.buffers.values().map(|buffer| buffer.unread).sum();
            let mentioned = session.model.buffers.values().any(|buffer| buffer.mentioned);
            let online = session.sender.is_some();
            let name = session.server.title();
            let initials: String = name.trim_start_matches("irc.").chars().take(2).flat_map(char::to_uppercase).collect();
            let initials = text(initials).size(16).font(SEMIBOLD).color(if online { colors().title } else { colors().faint });
            let mark = if selected { 36.0 } else if unread > 0 { 10.0 } else { 0.0 };
            let image = match &session.logo {
                Some([round, square]) => button(Show(if selected { square } else { round })).padding(0).style(flat(Some(Color::TRANSPARENT), 0.0)),
                None => round_button(initials, selected, unread > 0),
            };
            let entry = row![
                bar(4, mark, colors().title, border::right(4)),
                space().width(8),
                tip(image.on_press(Message::Select(index)), name),
            ]
            .align_y(Center);
            let mut cell = stack![container(entry).padding(padding::top(4))].width(72).height(52);
            if unread > 0 {
                cell = cell.push(container(badge(unread, mentioned)).align_right(Fill).padding(padding::right(8)));
            }
            if !online {
                let dot = bar(12, 12, AMBER, border::radius(6));
                cell = cell.push(container(dot).align_right(Fill).align_bottom(Fill).padding(padding::right(8)));
            }
            servers = servers.push(cell);
        }

        let rail = column![
            add,
            bar(40, 2, colors().line, border::radius(1)),
            scrollable(servers).direction(Direction::Vertical(Scrollbar::hidden())).height(Fill),
            round(ORBIT, features::TITLE.get(), Some(Message::Feature(features::Do::Open(features::Tab::Settings)))),
            round(BELL, t("Notifications", "Powiadomienia"), Some(Message::Alerts(Scope::All))),
            round(SETTINGS, t("Settings", "Ustawienia"), Some(Message::Settings)),
        ]
        .spacing(16)
        .align_x(Center);
        container(rail).padding([12, 0]).center_x(72).height(Fill).style(|_| container::background(colors().rail)).into()
    }

    /// Channels and private conversations of the open server.
    /// The channels, and below them the private conversations. Those take the height they need, up to a half.
    fn chats<'a>(&'a self, session: &'a Session, height: f32) -> Element<'a, Message> {
        let connected = session.sender.is_some();
        let mut channels = Vec::new();
        for (key, buffer) in &session.model.buffers {
            let selected = *key == session.model.active;
            if is_channel(key) {
                let place = session.server.channels.iter().position(|channel| channel.eq_ignore_ascii_case(key));
                channels.push((place.unwrap_or(usize::MAX), self.conversation(key, buffer, selected)));
            }
        }
        let people = session.model.private(self.client.alphabetical, self.client.recent_first, self.client.unread_first);
        let count = people.len();
        let mut people = column(people.into_iter().map(|(key, buffer)| self.conversation(key, buffer, *key == session.model.active))).spacing(4);
        // In the order they were joined or entered in the settings.
        channels.sort_by_key(|(place, _)| *place);
        let channels = column(channels.into_iter().map(|(_, entry)| entry)).spacing(4);
        let server = &session.model.buffers[SERVER];
        let messages = row![
            icon(SCROLL, 16.0, colors().muted),
            text(t("Server messages", "Wiadomości serwera"))
                .size(12)
                .font(SEMIBOLD)
                .color(if server.unread > 0 { colors().title } else { colors().body })
        ];
        let background = (session.model.active == SERVER).then_some(colors().line);
        let messages = button(messages.spacing(8).align_y(Center))
            .width(Fill)
            .padding([6, 8])
            .style(flat(background, 6.0))
            .on_press_with(move || Message::Open(self.active, SERVER.into()));
        if count == 0 {
            let none = text(t("No active private messages", "Brak aktywnych prywatnych wiadomości"));
            people = people.push(container(none.size(12).font(ITALIC).color(colors().faint)).padding([12, 8]));
        }

        let top = column![
            space().height(8),
            messages,
            quick::open(),
            space().height(8),
            bar(Fill, 1, colors().line, border::radius(0)),
            space().height(8),
            section(t("Text channels", "Kanały tekstowe").into(), t("Join channel", "Dołącz do kanału"), connected.then_some(Message::Prompt(true))),
            channels,
        ];
        let split = container(bar(Fill, 1, colors().line, border::radius(0))).padding([4, 12]);
        let private = format!("{} ({count})", t("Private messages", "Wiadomości prywatne"));
        let bottom = column![
            container(section(private, t("Start private message", "Rozpocznij prywatną wiadomość"), Some(Message::Prompt(false)))).padding([4, 12]),
            scroll(container(people).padding(padding::horizontal(12).bottom(8))),
        ];
        column![scroll(container(top).padding([0, 12])).height(Fill), split, container(bottom).max_height(height / 2.0)].into()
    }

    fn sidebar<'a>(&'a self, session: &'a Session) -> Element<'a, Message> {
        let title = row![
            container(text(session.server.title()).size(16).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None)).width(Fill).clip(true),
            icon(CHEVRON_DOWN, 20.0, colors().title),
        ]
        .height(Fill)
        .align_y(Center);
        let header = button(title).width(Fill).height(46).padding([0, 12]).style(flat(None, 0.0)).on_press(Message::Menu);

        let mut panel = column![
            header,
            bar(Fill, 2, colors().edge, border::radius(0)),
            responsive(move |size| self.chats(session, size.height)),
        ];
        let history_errors = self.sessions.iter().filter_map(|session| session.model.history_error.as_ref());
        for error in self.error.iter().chain(history_errors) {
            panel = panel.push(container(text(error).size(12).color(ROSE).wrapping(WRAP)).padding([4, 12]));
        }
        container(panel).width(240).height(Fill).style(|_| container::background(colors().side)).into()
    }

    fn conversation<'a>(&'a self, key: &'a str, buffer: &'a Buffer, selected: bool) -> Element<'a, Message> {
        let channel = is_channel(key);
        let unread = buffer.unread > 0;
        let muted = channel && self.is_muted(key);
        let accent = if buffer.mentioned || !channel { ROSE } else { INDIGO };
        let image = if channel {
            icon(HASH, 20.0, if selected { colors().body } else if unread { colors().link } else if muted { colors().faint } else { colors().muted })
        } else {
            let model = &self.sessions[self.active].model;
            let face = avatar(&buffer.name, 28.0, self.sessions[self.active].face(&buffer.name));
            let color = match (model.is_present(&buffer.name), model.away(&buffer.name)) {
                (_, Some(_)) => Some(colors().warning),
                (Some(true), None) => Some(colors().online),
                (Some(false), None) => Some(colors().faint),
                (None, None) => None,
            };
            let dot = color.map(|color| {
                let dot = container(bar(8, 8, color, border::radius(4))).padding(2).style(|_| container::background(colors().side).border(border::rounded(6)));
                container(dot).align_right(28).align_bottom(28)
            });
            stack![face].push(dot).into()
        };
        let crossed = muted && !selected && !unread;
        let span = text::Span::<(), Font>::new(title(&buffer.name)).strikethrough(crossed);
        let name = rich_text([span])
            .font(if unread { BOLD } else { SEMIBOLD })
            .color(if selected || unread { colors().title } else if muted { colors().faint } else { colors().muted })
            .wrapping(text::Wrapping::None);
        let mut content = row![image, container(name).width(Fill).clip(true)].spacing(8).align_y(Center);
        if unread {
            content = content.push(badge(buffer.unread, buffer.mentioned || !channel));
        }
        if muted {
            content = content.push(icon(BELL_OFF, 16.0, colors().faint));
        }
        let session = &self.sessions[self.active];
        if channel && session.server.key(key).is_some() {
            content = content.push(icon(LOCK, 14.0, AMBER));
        }
        let temporary = channel && session.is_temporary(key);
        if temporary {
            content = content.push(icon(BOOKMARK, 14.0, colors().faint));
        }
        let background = if selected { Some(colors().line) } else { unread.then(|| if channel { INDIGO } else { ROSE }.scale_alpha(0.15)) };
        let entry = button(content)
            .width(Fill)
            .padding(8)
            .style(flat(background, 6.0))
            .on_press_with(move || Message::Open(self.active, key.into()));
        let mark = container(bar(6, if unread { 16 } else { 0 }, accent, border::right(6))).center_y(Fill);
        let label = if channel { t("Leave", "Opuść") } else { t("Close PM", "Zamknij PW") };
        let action = |image, message: fn(String) -> Message, label| {
            tip(button(icon(image, 16.0, colors().body)).padding(2).style(flat(Some(colors().solid), 4.0)).on_press_with(move || message(key.into())), label)
        };
        let mut actions = row![].spacing(4);
        if channel {
            let label = if muted { t("Unmute channel", "Włącz powiadomienia kanału") } else { t("Mute channel", "Wycisz kanał") };
            actions = actions.push(action(if muted { BELL_OFF } else { BELL }, Message::Mute, label));
        }
        if temporary {
            let label = t("Temporary channel (gone after a restart): click to keep it", "Kanał tymczasowy (znika po restarcie): kliknij, żeby go zachować");
            actions = actions.push(action(BOOKMARK, |name| Message::Channel(Do::Keep(name)), label));
        }
        let actions = actions.push(action(X, Message::Leave, label));
        let content = hover(stack![entry, mark], container(actions).align_right(Fill).center_y(Fill).padding(padding::right(8)));
        let content = mouse_area(content).on_right_press(Message::Channel(Do::Menu(buffer.name.clone())));
        let index = self.active;
        draggable(content, move |at| Message::Tile(tiles::Do::Lift(index, key.into(), at)), Message::Tile(tiles::Do::Drop))
    }

    fn header<'a>(&'a self, session: &'a Session, buffer: &'a Buffer) -> Element<'a, Message> {
        let key = &session.model.active;
        let toggle = |image, panel, hide, show| {
            let hidden = self.hidden.contains(&panel);
            let color = if hidden { colors().muted } else { colors().link };
            let button = button(icon(image, 20.0, color)).padding(6).style(flat(None, 8.0)).on_press(Message::Toggle(panel));
            tooltip(button, tip_box(if hidden { show } else { hide }), tooltip::Position::Bottom)
        };
        let mut header = row![
            toggle(SERVERS, Panel::Servers, t("Hide server list", "Ukryj listę serwerów"), t("Show server list", "Pokaż listę serwerów")),
            toggle(PANEL, Panel::Channels, t("Hide channel list", "Ukryj listę kanałów"), t("Show channel list", "Pokaż listę kanałów")),
            space().width(0),
        ]
        .spacing(8)
        .align_y(Center);
        header = header.push(if key == SERVER {
            icon(SCROLL, 20.0, colors().muted)
        } else if is_channel(key) {
            icon(HASH, 20.0, colors().muted)
        } else {
            space().into()
        });
        let name = text(title(&buffer.name)).size(16).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None);
        header = header.push(if key == SERVER || is_channel(key) {
            name.into()
        } else {
            person(row![avatar(&buffer.name, 32.0, session.face(&buffer.name)), name].spacing(8).align_y(Center), Person::Partner, self.over.as_ref())
        });
        let topic = match (is_channel(key), buffer.topic.as_str()) {
            (false, _) => row![],
            (true, "") => row![text(t("No topic set", "Brak tematu")).font(ITALIC).color(colors().faint).size(12).wrapping(text::Wrapping::None)],
            (true, topic) => {
                let spans: Vec<text::Span<'a, String, Font>> = link_spans(topic).collect();
                row![rich_text(spans).on_link_click(Message::Link).color(colors().muted).size(12).wrapping(text::Wrapping::None)]
            }
        };
        if is_channel(key) {
            header = header.push(space().width(4)).push(bar(1, 16, colors().line, border::radius(0))).push(space().width(4));
        }
        if is_channel(key) && session.sender.is_some() {
            let edit = button(icon(PENCIL, 14.0, colors().muted)).padding(4).style(flat(None, 4.0)).on_press(Message::Channel(Do::Topic));
            header = header.push(tooltip(edit, tip_box(t("Edit channel topic", "Edytuj temat kanału")), tooltip::Position::Bottom));
        }
        header = header.push(container(topic).width(Fill).clip(true));
        let shows_status = match self.client.status {
            Status::Always => true,
            Status::Problems => session.sender.is_none(),
            Status::Never => false,
        };
        header = header.push(shows_status.then(|| status(session)));
        let bookmarks = button(icon(BOOKMARK, 20.0, colors().muted)).padding(6).style(flat(None, 8.0)).on_press(Message::Bookmarks);
        header = header.push(tooltip(bookmarks, tip_box(t("Bookmarks", "Zakładki")), tooltip::Position::Bottom));
        let label = text(t("Release notes", "Zmiany wersji")).size(12).font(SEMIBOLD).color(Color::WHITE).wrapping(text::Wrapping::None);
        let changes = button(row![icon(HISTORY, 14.0, Color::WHITE), label].spacing(6).align_y(Center)).padding([6, 10]);
        header = header.push(changes.style(filled(color!(0x059669), Color::WHITE)).on_press(Message::Changelog(crate::changelog::Do::Load)));
        if key != SERVER {
            let bell = icon(if is_channel(key) && self.is_muted(key) { BELL_OFF } else { BELL }, 20.0, colors().muted);
            let scope = Scope::Chat(session.server.id.clone(), buffer.name.clone());
            let bell = button(bell).padding(6).style(flat(None, 8.0)).on_press(Message::Alerts(scope));
            header = header.push(tooltip(bell, tip_box(t("Notifications of this conversation", "Powiadomienia tej rozmowy")), tooltip::Position::Bottom));
        }
        if session.connection.is_none() {
            header = header.push(primary(t("Connect", "Połącz")).padding([5, 12]).on_press(Message::Connect));
        }
        header = header.push((key != SERVER).then(|| search::field(self.search.as_ref())));
        if !buffer.members.is_empty() {
            header = header.push(toggle(
                USERS,
                Panel::Users,
                t("Hide user list", "Ukryj listę użytkowników"),
                t("Show user list", "Pokaż listę użytkowników"),
            ));
        }
        container(header).padding([0, 12]).center_y(46).into()
    }

    /// Shows where a conversation dragged from the list would go.
    fn lifted<'a>(&'a self, lifted: &'a tiles::Lifted) -> Element<'a, Message> {
        let part = self.drop_place(lifted.at).map(|(_, _, part)| {
            let part_style = |_: &Theme| container::background(INDIGO.scale_alpha(0.25)).border(border::width(2).color(INDIGO));
            container(container(space()).width(part.width).height(part.height).style(part_style)).padding(padding::left(part.x).top(part.y))
        });
        let name = self.sessions.get(self.active).and_then(|session| session.model.buffers.get(&lifted.name)).map_or(lifted.name.as_str(), |buffer| title(&buffer.name));
        let label = container(tip_box(name)).padding(padding::left(lifted.at.x + 12.0).top(lifted.at.y + 12.0));
        stack![space().width(Fill).height(Fill)].push(part).push(label).into()
    }

    /// The open conversation, among others when there are several tiles.
    fn tiled_chats<'a>(&'a self, session: &'a Session, buffer: &'a Buffer) -> Element<'a, Message> {
        let grid = &self.tiles.grid;
        let size = self.chat_size();
        if grid.len() == 1 {
            return self.chat(session, &session.model.active, buffer, self.tiles.current().away, true, size.width);
        }
        let regions = grid.layout().pane_regions(tiles::GAP, tiles::LEAST, size);
        let grid = PaneGrid::new(grid, |pane, tile, _| {
            let is_focused = pane == self.tiles.focused;
            let (server, key) = &tile.place;
            let session = self.sessions.iter().find(|session| session.server.id == *server);
            let Some((session, buffer)) = session.and_then(|session| Some((session, session.model.buffers.get(key)?))) else { return pane_grid::Content::new(space()) };
            let width = regions.get(&pane).map_or(size.width, |region| region.width);
            // Each has its own list, so nothing moves when the focus does.
            let has_users = width >= WITH_USERS && !buffer.members.is_empty() && !self.hidden.contains(&Panel::Users);
            let width = if has_users { width - USERS_WIDTH as f32 } else { width };
            let chat = row![self.chat(session, key, buffer, tile.away, is_focused, width)].push(has_users.then(|| self.users(session, buffer, USERS_WIDTH, is_focused)));
            let chat = Element::from(chat).map(move |message| Message::Tile(tiles::Do::In(pane, Box::new(message))));
            let color = if is_focused { colors().title } else { colors().muted };
            let image = if key == SERVER {
                icon(SCROLL, 16.0, colors().muted)
            } else if is_channel(key) {
                icon(HASH, 16.0, colors().muted)
            } else {
                avatar(&buffer.name, 20.0, session.face(&buffer.name))
            };
            let mut name = row![image, text(title(&buffer.name)).size(14).font(SEMIBOLD).color(color).wrapping(text::Wrapping::None)].spacing(8).align_y(Center);
            if self.sessions.len() > 1 && key != SERVER {
                name = name.push(text(session.server.title()).size(12).color(colors().faint).wrapping(text::Wrapping::None));
            }
            let close = button(icon(X, 14.0, colors().muted)).padding(5).style(flat(None, 4.0)).on_press(Message::Tile(tiles::Do::Close(Some(pane))));
            let close = tooltip(close, tip_box(t("Close tile (Ctrl+W)", "Zamknij kafelek (Ctrl+W)")), tooltip::Position::Bottom);
            let bar = pane_grid::TitleBar::new(container(name).height(24).align_y(Center).clip(true)).controls(pane_grid::Controls::new(close));
            // The frame shows in the place left around the chat.
            let body = container(container(chat).style(|_| container::background(colors().chat))).padding(padding::all(1).top(0));
            let border = border::width(1).color(if is_focused { INDIGO } else { colors().line });
            pane_grid::Content::new(body)
                .title_bar(bar.always_show_controls().padding([4, 10]))
                .style(move |_| container::background(colors().side).border(border))
        });
        let highlight = |color: Color| pane_grid::Line { color, width: 2.0 };
        grid.spacing(tiles::GAP)
            .min_size(tiles::LEAST)
            .on_click(|pane| Message::Tile(tiles::Do::Click(pane)))
            .on_drag(|event| Message::Tile(tiles::Do::Drag(event)))
            .on_resize(4, |event| Message::Tile(tiles::Do::Resize(event)))
            .style(move |_| pane_grid::Style {
                hovered_region: pane_grid::Highlight { background: INDIGO.scale_alpha(0.25).into(), border: border::width(2).color(INDIGO) },
                picked_split: highlight(INDIGO),
                hovered_split: highlight(colors().outline),
            })
            .into()
    }

    /// `away` is the number of the next message at the time the user left the end.
    fn chat<'a>(&'a self, session: &'a Session, key: &'a str, buffer: &'a Buffer, away: Option<i64>, is_focused: bool, width: f32) -> Element<'a, Message> {
        let composer = self.composer_of(session, key, is_focused);
        let mut lines = column![].padding([16, 0]).width(Fill);
        if key == SERVER {
            // `as_log` expects a heading.
            lines = lines.push(space());
        } else {
            lines = lines.push(if buffer.lines.len() >= buffer.limit {
                let label = text(t("Show older messages", "Pokaż starsze wiadomości")).size(12).line_height(LINE).font(SEMIBOLD).color(colors().link);
                Element::from(container(button(label).style(flat(None, 6.0)).on_press(Message::ShowOlder)).center_x(Fill))
            } else {
                welcome(buffer)
            });
        }
        let names = session.server.names.unwrap_or(self.client.names);
        let look = Look {
            session,
            client: &self.client,
            me: &session.model.nick,
            media: self.client.previews.then_some(&self.media),
            folds: session.server.fold_images.unwrap_or(self.client.fold_images),
            revealed: &self.revealed,
            can_reply: key != SERVER,
            can_react: key != SERVER && session.sender.is_some(),
            bookmarks: self.bookmarks.iter().filter(|mark| mark.is_in(&session.server.id, &buffer.name)).collect(),
            reactions: self.shared.reactions.chat(&session.server.id, &buffer.name),
            found: self.found.filter(|_| is_focused).map(|(number, _)| number),
            answered: composer.reply.as_ref().map(|(number, _)| *number),
            over: self.over.as_ref().filter(|_| is_focused),
        };
        let new_from = buffer.lines.len().checked_sub(buffer.fresh).filter(|_| buffer.fresh > 0);
        // Everything else the server says has its own place, where nothing is left out.
        let events = (key != SERVER).then(|| {
            let lines = buffer.lines.iter().map(|line| (line.nick.is_none() && !line.is_gap()).then_some(line.text.as_str()));
            events::arrange(lines, &self.client.events, self.client.fold_events, new_from, polish())
        });
        let mut previous: Option<&Line> = None;
        for (index, line) in buffer.lines.iter().enumerate() {
            let is_new = new_from == Some(index);
            if is_new {
                lines = lines.push(divider(is_focused));
            }
            let row = events.as_ref().map_or(&events::Row::AsIs, |events| &events[index]);
            if *row == events::Row::Hidden {
                // Keeps the count of rows, by which `as_log` tells them apart.
                lines = lines.push(space());
                continue;
            }
            if line.is_gap() {
                let label = text(t("Later messages are left out here", "Tu pominięto późniejsze wiadomości")).size(12).font(ITALIC).color(colors().muted);
                let line = || container(bar(Fill, 1, colors().line, border::radius(0))).width(Fill);
                lines = lines.push(container(row![line(), label, line()].spacing(12).align_y(Center)).padding([12, 16]));
                previous = None;
                continue;
            }
            if line.nick.is_none() {
                let shown = if let events::Row::Folded(text) = row { text.clone() } else { system_text(&line.text, polish()) };
                lines = lines.push(event(line, &shown, &look));
                previous = None;
                continue;
            }
            let hidden = hidden_key(line);
            if line.ignored && !self.revealed.contains(&hidden) {
                lines = lines.push(ignored(line, hidden, &look));
                previous = None;
                continue;
            }
            let compact = !is_new && previous.is_some_and(|previous| continues(previous, line));
            let name = line.nick.as_deref().map(|nick| session.model.display_name(nick, names));
            let number = buffer.first + index as i64;
            let shown = message(line, number, name, compact, &look);
            lines = lines.push(if line.deleted { shown } else { mouse_area(shown).on_right_press(Message::MessageMenu(number)).into() });
            previous = Some(line);
        }

        let lines = scrollable(as_log(lines, buffer.first, Message::Away))
            .auto_scroll(true)
            .id(if is_focused { LINES_ID } else { "other lines" })
            .direction(Direction::Vertical(Scrollbar::new().width(12).scroller_width(8).spacing(0)))
            .style(|_, status| scroll_style(status, Some(colors().side)))
            .anchor_bottom()
            .height(Fill)
            .width(Fill);
        let mut above = stack![lines];
        if let Some(end) = away {
            let label = text(t("Jump to latest", "Przejdź do najnowszych")).size(12).font(SEMIBOLD).color(Color::WHITE);
            let mut label = row![icon(ARROW_TO_END, 16.0, Color::WHITE), label].spacing(8).align_y(Center);
            let seen = usize::try_from(end - buffer.first).unwrap_or(0);
            let new = buffer.lines.iter().skip(seen).filter(|line| line.nick.is_some()).count();
            if new > 0 {
                label = label.push(badge(new, true));
            }
            let style = |theme: &Theme, status| motion::Style { border: border::rounded(16), ..filled(INDIGO, Color::WHITE)(theme, status) };
            let jump = button(label).padding([8, 12]).style(style).on_press(Message::ShowNewest);
            // Not see-through, since the text of the chat is below.
            let jump = container(jump).style(|_| container::background(colors().chat).border(border::rounded(16)));
            above = above.push(container(jump).padding(padding::all(16).right(28)).align_right(Fill).align_bottom(Fill));
        }
        if let Some(popup) = &composer.popup {
            let close = Message::Compose(Compose::Popup(None));
            above = above.push(mouse_area(space().width(Fill).height(Fill)).on_press(close));
            above = above.push(container(motion::unfold(composer.popup(popup), true)).padding(padding::horizontal(16)).align_right(Fill).align_bottom(Fill));
        }
        column![above, self.message_field(session, key, buffer, is_focused, width)].width(Fill).into()
    }

    fn users<'a>(&'a self, session: &'a Session, buffer: &'a Buffer, width: u32, is_focused: bool) -> Element<'a, Message> {
        let names = session.server.names.unwrap_or(self.client.names);
        const USERS_GROUP: usize = ROLES.len() - 1;
        const AWAY_GROUP: usize = ROLES.len();
        let is_grouped = self.client.group_roles;
        // The map sorts by nick, so every group is sorted too.
        let mut groups: [Vec<&str>; ROLES.len() + 1] = Default::default();
        for (prefixes, nick) in buffer.members.values() {
            let group = match role_of(prefixes) {
                _ if !is_grouped => USERS_GROUP,
                _ if session.model.away(nick).is_some() => AWAY_GROUP,
                role => role.unwrap_or(USERS_GROUP),
            };
            groups[group].push(nick);
        }
        if names != Names::Nick {
            groups.iter_mut().for_each(|group| group.sort_by_cached_key(|nick| session.model.display_name(nick, names).to_lowercase()));
        }
        let mut title = row![container(caption(format!("{} — {}", t("Users", "Użytkownicy"), buffer.members.len()))).width(Fill)].align_y(Center);
        if session.sender.is_some() {
            let refresh = button(motion::turning(REFRESH, 14.0, colors().muted, buffer.refreshed)).padding(4).style(flat(None, 4.0)).on_press(Message::RefreshUsers);
            title = title.push(tooltip(refresh, tip_box(t("Refresh user list", "Odśwież listę użytkowników")), tooltip::Position::Bottom));
        }
        let mut list = column![container(title.height(22)).padding(padding::all(8).top(0).bottom(4))];
        // A lone group of plain users would only repeat the title.
        let has_headers = groups.iter().enumerate().any(|(index, group)| index != USERS_GROUP && !group.is_empty());
        // shortcut: the whole list is laid out, so it is cut; virtualize it to show everyone.
        let mut room = VISIBLE_MEMBERS;
        let mut hidden = 0;
        let titles = ROLES.into_iter().chain([(' ', "Away", "Nieobecni", USER, colors().muted)]);
        for (index, ((_, en, pl, image, color), nicks)) in titles.zip(groups).enumerate() {
            let folded = self.folded.contains(&index);
            if has_headers && !nicks.is_empty() {
                let mut header = row![icon(if folded { CHEVRON_RIGHT } else { CHEVRON_DOWN }, 12.0, colors().muted)].spacing(6).align_y(Center);
                if index < USERS_GROUP {
                    header = header.push(icon(image, 14.0, color));
                }
                header = header.push(caption(format!("{} — {}", t(en, pl), nicks.len())));
                list = list.push(button(header).width(Fill).padding(padding::all(8).top(12).bottom(4)).style(flat(None, 6.0)).on_press(Message::Fold(index)));
                if folded {
                    continue;
                }
            }
            hidden += nicks.len().saturating_sub(room);
            for nick in nicks.into_iter().take(room) {
                room -= 1;
                // Inside the group of a role the header already tells it.
                let role = buffer.members.get(&nick.to_lowercase()).and_then(|(prefixes, _)| role_of(prefixes)).filter(|_| !is_grouped || index == AWAY_GROUP);
                let user = self.user(session, nick, session.model.display_name(nick, names), role, is_focused);
                // The panel's colour over it makes it paler.
                let veil = container(space()).width(Fill).height(Fill).style(|_| container::background(colors().side.scale_alpha(0.4)));
                list = list.push(if index == AWAY_GROUP { stack![user, veil].into() } else { user });
            }
        }
        if hidden > 0 {
            let more = if polish() { format!("i jeszcze {hidden}") } else { format!("and {hidden} more") };
            list = list.push(container(text(more).size(12).color(colors().muted)).padding(8));
        }
        let panel = scroll(container(list.width(Fill)).padding(padding::horizontal(8).vertical(16))).height(Fill);
        row![
            bar(1, Fill, colors().edge, border::radius(0)),
            container(panel).width(width - 1).height(Fill).style(|_| container::background(colors().side)),
        ]
        .into()
    }

    fn user<'a>(&'a self, session: &'a Session, nick: &'a str, name: &'a str, role: Option<usize>, is_focused: bool) -> Element<'a, Message> {
        let one_line = |label: Label<'a>| Element::from(Label { wrapping: text::Wrapping::None, ..label });
        let status = |text, color| one_line(Label { line_height: text::LineHeight::Absolute(14.into()), ..label(text, 11.0, FONT, color) });
        let name = column![
            one_line(label(name, 14.0, MEDIUM, colors().body)),
            match session.model.away(nick) {
                Some(reason) => status(away_text(reason), colors().warning),
                None => status("Online".into(), colors().online),
            },
        ];
        let is_me = nick.eq_ignore_ascii_case(&session.model.nick);
        let mut face = stack![avatar(nick, 32.0, session.face(nick))];
        if session.model.away(nick).is_some() {
            let dot = container(bar(10, 10, colors().warning, border::radius(5))).padding(2).style(|_| container::background(colors().side).border(border::rounded(7)));
            face = face.push(container(dot).align_right(32).align_bottom(32));
        }
        let role = role.map(|role| icon(ROLES[role].3, 16.0, ROLES[role].4));
        // A tile can show another server than the open one.
        let index = self.sessions.iter().position(|other| other.server.id == session.server.id);
        let entry = button(row![face, container(name).width(Fill).clip(true), role].spacing(8).align_y(Center))
            .width(Fill)
            .padding([4, 8])
            .style(flat(None, 6.0))
            .on_press_maybe(index.filter(|_| !is_me).map(|index| Message::Open(index, nick.into())));
        person(entry, Person::Member(nick.into()), self.over.as_ref().filter(|_| is_focused))
    }

    /// Who someone is, next to where the pointer found them.
    fn person_card<'a>(&'a self, session: &'a Session, card: &'a Card, window: Size) -> Element<'a, Message> {
        const WIDTH: f32 = 288.0;
        /// How much of an address fits into a line.
        const COLUMNS: usize = 30;
        let nick = card.nick.as_str();
        let model = &session.model;
        let name = model.display_name(nick, session.server.names.unwrap_or(self.client.names));
        let label = if nick.eq_ignore_ascii_case(&model.nick) { t("Message yourself", "Napisz do siebie") } else { t("Message", "Wiadomość") };
        let write = row![icon(MESSAGE, 14.0, Color::WHITE), text(label).size(12).font(MEDIUM).color(Color::WHITE)].spacing(6).align_y(Center);
        let write = button(write).height(32).padding([8, 12]).style(filled(INDIGO_DARK, Color::WHITE)).on_press(Message::Open(self.active, nick.into()));
        let member = model.buffers[&model.active].members.get(&nick.to_lowercase());
        let role = member.and_then(|(prefixes, _)| role_of(prefixes));
        let role = role.map(|role| {
            let (_, _, _, image, color) = ROLES[role];
            row![icon(image, 16.0, color), text(ROLE_NAMES[role].get()).size(12).font(MEDIUM).color(color)].spacing(6).align_y(Center)
        });

        let fact = |label: &'a str, value: String, font, color| {
            let value = text(value).size(11).font(font).color(color).align_x(iced::alignment::Horizontal::Right).wrapping(text::Wrapping::Glyph).width(Fill);
            row![text(label).size(11).font(MEDIUM).color(colors().muted), value].spacing(8).into()
        };
        let mut facts: Vec<Element<'a, Message>> = Vec::new();
        let is_gone = model.is_present(nick) == Some(false);
        let away = if is_gone { Some(t("Offline", "Niepołączony").to_string()) } else { model.away(nick).map(away_text) };
        let address = model.address(nick);
        facts.extend(away.clone().map(|away| fact("Status:", away, SEMIBOLD, colors().warning)));
        facts.push(fact("Username:", nick.into(), Font::MONOSPACE, colors().body));
        if name != nick {
            facts.push(fact("RealName:", name.into(), Font::DEFAULT, colors().body));
        }
        let version = session.luna.peers.get(&nick.to_lowercase()).map(|peer| format!("Luna {}", peer.version));
        facts.extend(version.map(|version| fact(t("Client:", "Klient:"), version, Font::DEFAULT, colors().link)));
        facts.extend(address.map(|address| fact("Host:", address.into(), Font::MONOSPACE, colors().body)));
        let extra = |value: Option<&str>| value.map_or(0, |value| value.chars().count().saturating_sub(1) / COLUMNS);
        let lines = facts.len() + extra(away.as_deref()) + extra(address);

        let content = column![
            row![avatar(nick, 56.0, session.face(nick)), space().width(Fill), write].align_y(Center),
            column![
                row![container(text(name).size(16).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None)).width(Fill).clip(true)].push(role).spacing(8).align_y(Center),
                text(format!("@{nick}")).size(12).font(Font::MONOSPACE).color(colors().muted).wrapping(text::Wrapping::Glyph),
            ]
            .spacing(2),
            column![bar(Fill, 1, colors().edge, border::radius(0)), space().height(6)].extend(facts).spacing(6),
        ];
        let content = container(content.spacing(14))
            .padding(16)
            .width(WIDTH)
            .style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)));
        let content = mouse_area(content).on_enter(Message::Over(Over::Card, true)).on_exit(Message::Over(Over::Card, false));

        let bounds = card.bounds;
        let (left, top) = match card.person {
            Person::Member(_) => (bounds.x - 4.0 - WIDTH, bounds.y),
            Person::Avatar(_) | Person::Author(_) => (bounds.x + bounds.width + 4.0, bounds.y),
            Person::Partner => (bounds.x, bounds.y + bounds.height + 4.0),
        };
        // The height is only known roughly before the card is laid out.
        let height = 180.0 + lines as f32 * 21.0;
        let left = left.min(window.width - WIDTH - 8.0).max(8.0);
        let top = top.min(window.height - height - 8.0).max(8.0);
        container(motion::unfold(opaque(content), false)).padding(padding::left(left).top(top)).into()
    }
}

impl App {
    /// Whether a channel of the open server is muted.
    fn is_muted(&self, channel: &str) -> bool {
        let scope = Scope::Chat(self.sessions[self.active].server.id.clone(), channel.into());
        self.alerts.effective(&scope).channels == Some(Channels::Off)
    }

    fn alert_settings<'a>(&'a self, scope: &'a Scope) -> Element<'a, Message> {
        let above = scope.above().map(|above| self.alerts.effective(&above));
        let (heading, about) = match scope {
            Scope::All => (t("Notifications", "Powiadomienia").to_string(), t("A server or a conversation can have its own settings.", "Serwer albo rozmowa może mieć własne ustawienia.")),
            Scope::Server(id) => {
                let name = self.sessions.iter().find(|session| session.server.id == *id).map_or("", |session| session.server.title());
                (format!("{}: {name}", t("Notifications", "Powiadomienia")), FROM_CLIENT.get())
            }
            Scope::Chat(_, chat) => (format!("{}: {chat}", t("Notifications", "Powiadomienia")), t("\"Default\" follows the settings of the server.", "„Domyślne” bierze wartość z ustawień serwera.")),
        };
        let has_channels = !matches!(scope, Scope::Chat(_, chat) if !is_channel(chat));
        let has_private = !matches!(scope, Scope::Chat(_, chat) if is_channel(chat));
        // On the top level there is nothing to inherit from, so what applies is shown as chosen.
        let own = if above.is_some() { self.alerts.own(scope) } else { self.alerts.effective(scope) };
        column![
            text(heading).size(20).font(BOLD).color(colors().title).wrapping(WRAP),
            text(about).size(12).color(colors().muted).wrapping(WRAP),
            rules(own, above, has_channels, has_private),
            row![space().width(Fill), primary(t("Close", "Zamknij")).on_press(Message::Cancel)],
        ]
        .spacing(12)
        .width(560)
        .into()
    }

    fn motd<'a>(&'a self, session: &'a Session) -> Element<'a, Message> {
        let lines = session.model.motd.iter().map(|line| {
            let spans: Vec<text::Span<'a, String, Font>> = link_spans(line).collect();
            let line = rich_text(spans).on_link_click(Message::Link).size(13).font(Font::MONOSPACE).color(colors().strong).wrapping(text::Wrapping::None);
            container(line).height(18).into()
        });
        let both = Direction::Both { vertical: Scrollbar::new().width(8).scroller_width(6), horizontal: Scrollbar::new().width(8).scroller_width(6) };
        let content = scrollable(container(column(lines)).padding(16)).auto_scroll(true).direction(both).style(|_, status| scroll_style(status, None)).width(Fill);
        let policy = pick(motd_choices(self.client.motd), &(session.server.motd, false), |(motd, nowhere)| Message::Motd(motd, nowhere));
        let mut content = column![container(content).max_height(420).style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().edge)))].spacing(8);
        if self.client.motd_previews {
            let links = session.model.motd.iter().flat_map(|line| split_links(line)).filter(|(is_link, link)| *is_link && previews(link, &self.client));
            let shown: Vec<_> = links.filter_map(|(_, link)| preview(link, &self.media, self.client.fold_images, &self.client)).collect();
            if !shown.is_empty() {
                content = content.push(container(scroll(column(shown))).max_height(360));
            }
        }
        column![
            row![icon(SCROLL, 20.0, INDIGO), text(t("Message of the day", "Wiadomość dnia")).size(18).font(BOLD).color(colors().title)].spacing(8).align_y(Center),
            text(session.server.title()).size(12).color(colors().muted).wrapping(WRAP),
            content,
            row![
                text(t("Show on connect:", "Pokaż po połączeniu:")).size(12).color(colors().muted),
                container(policy).width(Fill),
                primary(t("Close", "Zamknij")).on_press(Message::Cancel),
            ]
            .spacing(8)
            .align_y(Center),
        ]
        .spacing(12)
        .width(680)
        .into()
    }
}

/// A text in both languages that is used in more than one place.
struct Both(&'static str, &'static str);

impl Both {
    fn get(&self) -> &'static str {
        t(self.0, self.1)
    }
}

const MOTD_TITLE: Both = Both("Message of the day (MOTD)", "Wiadomość dnia (MOTD)");
const NAMES_TITLE: Both = Both("User display name format", "Format nazwy użytkownika");
const FOLD_TITLE: Both = Both("Image preview collapse", "Zwijanie podglądów obrazów");
const FROM_CLIENT: Both = Both(
    "Customize notification rules for messages on this server. Choose \"Default\" to inherit from client settings.",
    "Dostosuj reguły powiadomień dla wiadomości na tym serwerze. Wybierz „Domyślne”, aby dziedziczyć z ustawień klienta.",
);

fn motd_label(motd: Motd) -> &'static str {
    match motd {
        Motd::Changed => t("When changed", "Po zmianie"),
        Motd::Always => t("Always", "Zawsze"),
        Motd::Never => t("Never", "Nigdy"),
    }
}

fn names_label(names: Names) -> &'static str {
    match names {
        Names::Nick => t("Nickname", "Nick"),
        Names::RealName => t("Real name", "Prawdziwe imię"),
        Names::Username => t("Username", "Nazwa użytkownika"),
    }
}

const REPLY_MODES: [reply::Mode; 4] = [reply::Mode::Auto, reply::Mode::Tag, reply::Mode::Quote, reply::Mode::Both];

fn replies_label(mode: reply::Mode) -> &'static str {
    match mode {
        reply::Mode::Auto => t("Auto", "Auto"),
        reply::Mode::Tag => t("Modern IRCv3 only", "Tylko nowoczesne IRCv3"),
        reply::Mode::Quote => t("Legacy inline only", "Tylko starsze cytowanie inline"),
        reply::Mode::Both => t("Hybrid (both, recommended)", "Hybrydowe (oba, zalecane)"),
    }
}

fn fold_label(fold: bool) -> &'static str {
    if fold { t("Collapsed", "Zwinięte") } else { t("Expanded", "Rozwinięte") }
}

/// "Default" with the value it stands for.
fn default_label(value: &str) -> String {
    format!("{} ({value})", t("Default", "Domyślne"))
}

/// When a server shows its message of the day; `(_, true)` is never on any server.
fn motd_choices(client: Motd) -> Vec<((Option<Motd>, bool), String)> {
    let default = format!("{}: {}", t("global setting", "ustawienie globalne"), motd_label(client));
    vec![
        ((None, false), default_label(&default)),
        ((Some(Motd::Changed), false), t("Only when changed", "Tylko po zmianie").into()),
        ((Some(Motd::Always), false), t("Always show on connect", "Zawsze pokazuj po połączeniu").into()),
        ((Some(Motd::Never), false), t("Don't show again (this server)", "Nie pokazuj ponownie (ten serwer)").into()),
        ((None, true), t("Don't show again (all servers)", "Nie pokazuj ponownie (wszystkie serwery)").into()),
    ]
}

/// The notification settings of one level, a row for each.
fn rules<'a>(own: Rules, above: Option<Rules>, has_channels: bool, has_private: bool) -> Element<'a, Message> {
    let applied = own.or(above.unwrap_or_default());
    let on_off = [(true, t("Enabled", "Włączone").to_string()), (false, t("Disabled", "Wyłączone").to_string())];
    let modes = [
        (Channels::Mentions, t("Mentions only", "Tylko wzmianki").to_string()),
        (Channels::All, t("All messages", "Wszystkie wiadomości").to_string()),
        (Channels::Off, t("Disabled", "Wyłączone").to_string()),
    ];
    let tones = [
        (Tone::Chime, t("Harmonic Chime", "Harmonijny dzwonek").to_string()),
        (Tone::Ping, t("Crisp Ping", "Wyraźny ping").to_string()),
        (Tone::Bell, t("Warm Bell", "Ciepły dzwonek").to_string()),
        (Tone::Pop, t("Bubble Pop", "Bąbelkowy pop").to_string()),
        (Tone::Marimba, "Marimba".to_string()),
        (Tone::Glass, t("Glass Tap", "Szklane stuknięcie").to_string()),
    ];
    let pauses = [0, 1, 2, 3, 5, 10, 30, 60].map(|seconds| (seconds, format!("{seconds} s")));
    let line = |image, label, control: Element<'a, Message>| {
        let label = row![icon(image, 14.0, colors().faint), text(label).size(12).font(SEMIBOLD).color(colors().strong).wrapping(WRAP)].spacing(6).align_y(Center);
        let content = row![container(label).width(Fill), control].spacing(12).align_y(Center);
        column![bar(Fill, 1, colors().edge, border::radius(0)), container(content).padding([8, 0])].into()
    };
    let with_test = |tone: Option<Tone>, control| {
        let test = row![icon(PLAY_SOLID, 12.0, INDIGO), text("Test").size(12).font(MEDIUM)].spacing(6).align_y(Center);
        row![button(test).padding([7, 12]).style(outlined).on_press_maybe(tone.map(Message::TestTone)), control].spacing(8).align_y(Center).into()
    };

    let mut lines: Vec<Element<'a, Message>> = Vec::new();
    if has_channels {
        let control = choice(&modes, own.channels, above.map(|above| above.channels), Rule::Channels);
        lines.push(line(HASH, t("Channel notifications", "Powiadomienia o kanałach"), control));
    }
    if has_private {
        let control = choice(&on_off, own.private, above.map(|above| above.private), Rule::Private);
        lines.push(line(MESSAGE, t("Private message notifications", "Powiadomienia o prywatnych wiadomościach"), control));
    }
    let control = choice(&on_off, own.sound, above.map(|above| above.sound), Rule::Sound);
    lines.push(line(VOLUME, t("Sound alert", "Alert dźwiękowy"), control));
    if applied.sound == Some(true) && has_channels {
        let control = choice(&tones, own.tone, above.map(|above| above.tone), Rule::Tone);
        lines.push(line(VOLUME, t("Channel sound", "Dźwięk kanałów"), with_test(applied.tone, control)));
    }
    if applied.sound == Some(true) && has_private {
        let control = choice(&tones, own.private_tone, above.map(|above| above.private_tone), Rule::PrivateTone);
        lines.push(line(VOLUME, t("Private message sound", "Dźwięk prywatnych wiadomości"), with_test(applied.private_tone, control)));
    }
    let control = choice(&pauses, own.cooldown, above.map(|above| above.cooldown), Rule::Cooldown);
    lines.push(line(CLOCK, t("Pause between notifications", "Przerwa między powiadomieniami / limit"), control));
    let control = choice(&on_off, own.popup, above.map(|above| above.popup), Rule::Popup);
    lines.push(line(BELL, t("Desktop notification", "Powiadomienie na pulpicie"), control));
    let control = choice(&on_off, own.taskbar, above.map(|above| above.taskbar), Rule::Taskbar);
    lines.push(line(MONITOR, t("Taskbar alert", "Alert na pasku zadań"), control));
    column(lines).into()
}

/// A list of values. With `above`, the first one is "Default" and shows what it stands for.
fn choice<'a, T: Copy + PartialEq + 'static>(values: &[(T, String)], own: Option<T>, above: Option<Option<T>>, rule: fn(Option<T>) -> Rule) -> Element<'a, Message> {
    let default = above.map(|above| {
        let value = values.iter().find(|(value, _)| Some(*value) == above).map_or("", |(_, label)| label);
        (None, format!("🌐 {}", default_label(value)))
    });
    let options = default.into_iter().chain(values.iter().map(|(value, label)| (Some(*value), label.clone()))).collect();
    pick(options, &own, move |value| Message::Rule(rule(value))).into()
}

type Pick<'a, T> = pick_list::PickList<'a, Choice<T>, Vec<Choice<T>>, Choice<T>, Message>;

/// A list of labelled values with one chosen.
fn pick<'a, T: Clone + PartialEq + 'static>(options: Vec<(T, String)>, chosen: &T, message: impl Fn(T) -> Message + 'a) -> Pick<'a, T> {
    let options: Vec<Choice<T>> = options.into_iter().map(|(value, label)| Choice(value, label)).collect();
    let selected = options.iter().find(|option| option.0 == *chosen).cloned();
    pick_list(options, selected, move |option| message(option.0))
        .padding([7, 12])
        .text_size(12)
        .font(SEMIBOLD)
        .style(|_, status| {
            let active = !matches!(status, pick_list::Status::Active);
            pick_list::Style {
                text_color: colors().title,
                placeholder_color: colors().muted,
                handle_color: colors().title,
                background: colors().input.into(),
                border: border::rounded(4).width(1).color(if active { colors().accent } else { colors().line }),
            }
        })
        .menu_style(|_| menu::Style {
            background: colors().menu.into(),
            border: border::rounded(8).width(1).color(colors().line),
            text_color: colors().strong,
            selected_text_color: colors().on_accent,
            selected_background: colors().accent.into(),
            shadow: Shadow::default(),
        })
}

#[derive(Clone, PartialEq)]
struct Choice<T>(T, String);

impl<T> std::fmt::Display for Choice<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

/// A framed group of settings.
fn setting<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content).padding(14).width(Fill).style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().edge)))
}

/// A setting that is on or off.
fn switch<'a>(label: &'a str, about: &'a str, value: bool, message: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
    let texts = column![text(label).font(SEMIBOLD).color(colors().strong), text(about).size(12).color(colors().muted).wrapping(WRAP)].spacing(2).width(Fill);
    setting(row![texts, toggle(value, message)].spacing(12).align_y(Center)).into()
}

/// The switch of Windows 11.
fn toggle<'a>(value: bool, message: impl Fn(bool) -> Message + 'a) -> Element<'a, Message> {
    let off = Paint { back: Color::TRANSPARENT, frame: colors().outline, knob: colors().outline };
    let on = Paint { back: colors().accent, frame: colors().accent, knob: colors().on_accent };
    motion::switch(value, off, on, message)
}

/// A setting with an icon, an explanation and a control below.
fn card_with<'a>(image: &'static [u8], label: &'a str, about: &'a str, control: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let heading = row![icon(image, 16.0, INDIGO), text(label).font(SEMIBOLD).color(colors().strong)].spacing(8).align_y(Center);
    setting(column![heading, text(about).size(12).color(colors().muted).wrapping(WRAP), control.into()].spacing(10)).into()
}

/// Asks before a server is removed.
fn removal(session: &Session) -> Element<'_, Message> {
    let question = if polish() {
        format!("Serwer {} zniknie z Luny razem z ustawieniami. Historia rozmów zostanie na dysku.", session.server.title())
    } else {
        format!("The server {} will disappear from Luna with its settings. The history stays on the disk.", session.server.title())
    };
    let remove = button(text(t("Remove server", "Usuń serwer")).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
    column![
        text(t("Remove server", "Usuń serwer")).size(24).font(BOLD).color(colors().title).width(Fill).align_x(Center),
        text(question).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
        row![space().width(Fill), cancel(), remove.on_press(Message::ConfirmRemoval)].spacing(8),
    ]
    .spacing(16)
    .width(400)
    .into()
}

impl crate::Deleting {
    /// Asks before a message is deleted.
    fn view(&self) -> Element<'_, Message> {
        let delete = button(text(t("Delete", "Usuń")).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
        let about = t(
            "The server will ask the clients of others to hide it. Those with older clients or with their own logs may still have it.",
            "Serwer poprosi programy innych osób o jej ukrycie. Kto ma starszy program albo własne logi, nadal może ją mieć.",
        );
        let said = container(text(&self.text).color(colors().body).line_height(LINE).wrapping(WRAP)).max_height(100).clip(true);
        column![
            text(t("Delete message?", "Usunąć wiadomość?")).size(24).font(BOLD).color(colors().title).width(Fill).align_x(Center),
            setting(said),
            text(about).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
            row![space().width(Fill), cancel(), delete.on_press(Message::ConfirmDelete)].spacing(8),
        ]
        .spacing(16)
        .width(400)
        .into()
    }
}

/// Asks before a channel is left.
fn leaving(name: &str) -> Element<'_, Message> {
    let leave = button(text(t("Leave channel", "Opuść kanał")).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xe11d48), Color::WHITE));
    let about = t("You will no longer receive messages sent to this channel.", "Wiadomości wysyłane na ten kanał przestaną do Ciebie docierać.");
    column![
        text(format!("{} {name}", t("Leave", "Opuść"))).size(24).font(BOLD).color(colors().title).wrapping(WRAP).width(Fill).align_x(Center),
        text(about).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center),
        row![space().width(Fill), cancel(), leave.on_press(Message::ConfirmLeave)].spacing(8),
    ]
    .spacing(16)
    .width(400)
    .into()
}

/// The title and text of a notification for the `count`th message since the conversation was read.
pub fn popup_text(alert: &Alert, count: usize) -> (String, String) {
    popup_text_in(alert, count, polish())
}

fn popup_text_in(Alert { chat, sender, text, .. }: &Alert, count: usize, polish: bool) -> (String, String) {
    // Other control characters would make the notification invalid.
    let text: String = text.chars().filter(|c| !c.is_control()).collect();
    if count < 2 {
        let place = match (is_channel(chat), polish) {
            (true, _) => chat,
            (false, true) => "Prywatna wiadomość",
            (false, false) => "Private Message",
        };
        return (format!("{sender} ({place})"), text);
    }
    let new = match (polish, count % 10, count % 100) {
        (false, ..) => "new messages",
        (true, 2..=4, tens) if !(12..=14).contains(&tens) => "nowe wiadomości",
        _ => "nowych wiadomości",
    };
    (format!("{chat} ({count} {new})"), format!("{sender}: {text}"))
}

/// The name without the `#`, which is drawn as an icon.
fn title(name: &str) -> &str {
    name.strip_prefix('#').unwrap_or(name)
}

/// The dot saying whether the server is connected, with details when it is not.
fn status(session: &Session) -> Element<'_, Message> {
    let (color, label) = match (&session.connection, &session.sender, &session.closed) {
        (Some(_), Some(_), _) => (EMERALD, None),
        (Some(_), None, _) if !session.wanted => (AMBER, Some(t("Disconnecting…", "Rozłączanie…").to_string())),
        (Some(_), None, _) => (AMBER, Some(t("Connecting…", "Łączenie…").to_string())),
        (None, _, Some(reason)) => (ROSE, Some(format!("Offline: {reason}"))),
        (None, _, None) => (ROSE, Some("Offline".to_string())),
    };
    let wait = session.retry.map(|time| time.saturating_duration_since(Instant::now()).as_secs_f32().ceil());
    let label = label.map(|label| match wait {
        Some(wait) => format!("{label} · {} {wait} s", t("reconnecting in", "ponowne łączenie za")),
        None => label,
    });
    let mut content = row![bar(10, 10, color, border::radius(5))].spacing(8).align_y(Center);
    let tooltip_label = if label.is_some() { t("IRC server", "Serwer IRC") } else { t("IRC server: connected", "Serwer IRC: połączono") };
    if let Some(label) = label {
        content = content.push(text(label).size(12).font(MEDIUM).color(colors().body));
    }
    let pill = container(content)
        .padding([6, 12])
        .style(|_| container::background(colors().input).border(border::rounded(20).width(1).color(colors().line)));
    tooltip(pill, tip_box(tooltip_label), tooltip::Position::Bottom).into()
}

fn server_menu(session: &Session) -> Element<'_, Message> {
    let entry = |label, image, color, action| {
        button(row![text(label).font(MEDIUM).color(color).width(Fill), icon(image, 16.0, color)].align_y(Center))
            .width(Fill)
            .padding([8, 12])
            .style(flat(None, 4.0))
            .on_press_maybe(action)
    };
    let connection = if session.connection.is_some() || session.retry.is_some() {
        entry(t("Disconnect from server", "Rozłącz z serwerem"), UNPLUG, colors().warning, Some(Message::Disconnect))
    } else {
        entry(t("Connect to server", "Połącz z serwerem"), RADIO, colors().online, Some(Message::Connect))
    };
    let join = session.sender.is_some().then_some(Message::Prompt(true));
    container(column![
        entry(t("Server settings", "Ustawienia serwera"), SETTINGS, colors().muted, Some(Message::EditServer)),
        entry(t("Server notifications", "Powiadomienia serwera"), BELL, colors().muted, Some(Message::Alerts(Scope::Server(session.server.id.clone())))),
        entry(t("Join channel", "Dołącz do kanału"), PLUS, colors().muted, join),
        entry(t("Channel list", "Lista kanałów"), LIST, colors().muted, session.sender.is_some().then_some(Message::Channel(Do::List))),
        connection,
        entry(t("Remove server", "Usuń serwer"), TRASH, ROSE, Some(Message::Remove)),
    ])
    .padding(4)
    .width(224)
    .style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)))
    .into()
}

/// Shows a large window that takes most of the height.
fn sheet(content: Element<'_, Message>, can_close: bool) -> Element<'_, Message> {
    let card = container(content).height(Fill).max_width(896).style(|_| container::background(colors().dialog).border(border::rounded(8).width(1).color(colors().edge)));
    let appearing = Shown::default();
    let shown = appearing.clone();
    let card = container(motion::rise(opaque(card), appearing.clone(), colors().dialog, 8.0)).height(FillPortion(8)).align_x(Center);
    let middle = column![space().height(FillPortion(1)), card, space().height(FillPortion(1))].align_x(Center);
    let backdrop = mouse_area(container(middle).center_x(Fill).height(Fill).padding([0, 16]).style(move |_| container::background(Color::BLACK.scale_alpha(0.6 * shown.part()))));
    motion::appear(opaque(if can_close { backdrop.on_press(Message::Cancel) } else { backdrop }), appearing)
}

/// Shows a window above the app. A click outside closes it when it can be closed.
fn dialog(content: Element<'_, Message>, can_close: bool) -> Element<'_, Message> {
    framed(content, 24.0, can_close)
}

fn framed(content: Element<'_, Message>, padding: f32, can_close: bool) -> Element<'_, Message> {
    let card = container(content)
        .padding(padding)
        .style(|_| container::background(colors().dialog).border(border::rounded(8).width(1).color(colors().line)));
    let appearing = Shown::default();
    let shown = appearing.clone();
    let card = motion::rise(opaque(card), appearing.clone(), colors().dialog, 8.0);
    let mut backdrop = mouse_area(
        container(scrollable(card).direction(Direction::Vertical(Scrollbar::hidden())))
            .center(Fill)
            .padding(16)
            .style(move |_| container::background(Color::BLACK.scale_alpha(0.6 * shown.part()))),
    );
    if can_close {
        backdrop = backdrop.on_press(Message::Cancel);
    }
    motion::appear(opaque(backdrop), appearing)
}

impl Offer {
    fn view(&self) -> Element<'_, Message> {
        let versions = row![
            text(format!("v{}", update::current())).size(12).font(Font::MONOSPACE).color(colors().muted),
            icon(CHEVRON_RIGHT, 16.0, INDIGO),
            text(format!("v{}", self.release.version)).font(Font::MONOSPACE).color(colors().link),
        ];
        let versions = container(versions.spacing(12).align_y(Center)).center_x(Fill).padding(12);
        let mut content = column![
            text(t("New version available", "Dostępna nowa wersja")).size(20).font(BOLD).color(colors().title).width(Fill).align_x(Center),
            versions.style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().line))),
        ];
        if !self.release.notes.is_empty() {
            let notes = container(text(&self.release.notes).size(12).color(colors().body).wrapping(WRAP)).padding(12).width(Fill);
            let notes = container(scrollable(notes)).max_height(200).style(|_| container::background(colors().input).border(border::rounded(4)));
            content = content.push(column![text(t("What's new:", "Co nowego:")).size(12).font(BOLD).color(colors().body), notes].spacing(6));
        }
        if let Some(error) = &self.error {
            let failed = format!("{}: {error}", t("The update failed", "Aktualizacja nie powiodła się"));
            content = content.push(text(failed).size(12).color(ROSE).wrapping(WRAP));
        }
        let mut buttons = row![space().width(Fill)].spacing(8);
        if self.installing {
            buttons = buttons.push(text(t("Downloading update...", "Pobieranie aktualizacji...")).color(colors().link));
        } else {
            buttons = buttons.push(secondary(t("Remind me later", "Przypomnij mi później")).on_press(Message::Cancel));
            if self.error.is_some() {
                buttons = buttons.push(secondary(t("Open the website", "Otwórz stronę")).on_press(Message::Link(self.release.page().into())));
            }
            buttons = buttons.push(primary(t("Update now", "Aktualizuj teraz")).on_press(Message::InstallUpdate));
        }
        content.push(buttons.align_y(Center)).spacing(16).width(480).into()
    }
}

impl Link {
    fn view(&self) -> Element<'_, Message> {
        let host = link::host(&self.url);
        let address = container(text(&self.url).size(12).font(Font::MONOSPACE).color(colors().title).wrapping(WRAP).width(Fill))
            .padding(8)
            .style(|_| container::background(colors().input).border(border::rounded(4).width(1).color(colors().line)));
        let mut content = column![
            text(t("Open this link?", "Otworzyć ten link?")).size(20).font(BOLD).color(colors().title),
            text(t(
                "The link opens outside Luna. Check the address before you continue.",
                "Link otworzy się poza Luną. Sprawdź adres, zanim przejdziesz dalej.",
            ))
            .color(colors().muted),
            address,
        ];
        if link::is_suspicious(&host) {
            let warning = text(t(
                "This address uses a raw IP or look-alike characters, which scams often rely on.",
                "Ten adres używa surowego IP albo podobnie wyglądających znaków, na których często opierają się oszustwa.",
            ));
            content = content.push(warning.size(12).color(AMBER));
        }
        let trust = format!("{} {host}", t("Do not ask again for", "Nie pytaj ponownie dla"));
        content
            .push(checkbox(self.trust).label(trust).size(16).text_size(12).text_wrapping(WRAP).on_toggle(Message::TrustLink))
            .push(
                row![
                    space().width(Fill),
                    cancel(),
                    secondary(t("Copy link", "Kopiuj link")).on_press(Message::CopyLink),
                    primary(t("Open", "Otwórz")).on_press(Message::OpenLink),
                ]
                .spacing(8),
            )
            .spacing(16)
            .width(440)
            .into()
    }
}

impl Prompt {
    fn view(&self) -> Element<'_, Message> {
        let (heading, hint, action) = if self.channel {
            (t("Join channel", "Dołącz do kanału"), t("#channel", "#kanał"), t("Join", "Dołącz"))
        } else {
            (t("Start private message", "Rozpocznij prywatną wiadomość"), "Nick", t("Open", "Otwórz"))
        };
        let input = field(hint, &self.name).id(PROMPT_ID).on_input(Message::PromptInput).on_submit(Message::PromptSubmit);
        column![
            text(heading).size(20).font(BOLD).color(colors().title).width(Fill).align_x(Center),
            input,
        ]
        .push(self.channel.then(|| {
            let about = t("You will not join this channel again after restarting the app.", "Po restarcie aplikacji kanał nie otworzy się sam.");
            switch(t("Join temporarily", "Dołącz tymczasowo"), about, self.temporary, Message::PromptTemporary)
        }))
        .push(row![space().width(Fill), cancel(), primary(action).on_press(Message::PromptSubmit)].spacing(8))
        .spacing(16)
        .width(360)
        .into()
    }
}

/// What reveals the message of an ignored person.
pub fn hidden_key(line: &Line) -> String {
    format!("{SPOILER}{}-{}", line.time, line.text)
}

/// Whether a message belongs under the header of the one before it.
fn continues(previous: &Line, line: &Line) -> bool {
    let same_author = matches!((&previous.nick, &line.nick), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
    same_author && matches!((parse(&previous.time), parse(&line.time)), (Some(a), Some(b)) if b - a < TimeDelta::minutes(5))
}

fn parse(time: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok()
}

/// A time such as `2026-12-29 16:46:12` in the format of the settings.
fn show_time(time: &str, client: &Client) -> String {
    parse(time).map_or_else(|| time.to_string(), |date| dates::show(&date, client.dates.pattern(&client.custom_date), polish()))
}

/// A text with its links coloured and clickable.
fn link_spans<'a>(text: &'a str) -> impl Iterator<Item = text::Span<'a, String, Font>> {
    split_links(text).into_iter().map(|(is_link, part)| link_span(is_link, part))
}

fn link_span(is_link: bool, part: &str) -> text::Span<'_, String, Font> {
    let span = text::Span::new(part);
    if is_link { span.color(colors().link).link(part.to_string()) } else { span }
}

fn chat_text<'a>(spans: Vec<text::Span<'a, String, Font>>, color: Color) -> Element<'a, Message> {
    ChatText { spans, size: 14.0, line_height: LINE, color, selection: INDIGO.scale_alpha(0.6), on_link: Message::Link }.into()
}

/// What decides how messages look.
struct Look<'a> {
    session: &'a Session,
    client: &'a Client,
    me: &'a str,
    /// None when the previews are turned off.
    media: Option<&'a Media>,
    /// Whether images start folded.
    folds: bool,
    revealed: &'a HashSet<String>,
    can_reply: bool,
    can_react: bool,
    /// Those of this conversation.
    bookmarks: Vec<&'a Bookmark>,
    reactions: Option<&'a reactions::Chat>,
    /// The numbers of the message that was looked for and of the one being answered.
    found: Option<i64>,
    answered: Option<i64>,
    /// What is under the pointer.
    over: Option<&'a Over>,
}

fn short_time(line: &Line) -> &str {
    line.time.get(11..16).unwrap_or_default()
}

/// The time in front of a line of the compact layout.
fn dense_time<'a>(line: &Line) -> Label<'a> {
    Label { wrapping: text::Wrapping::None, ..label(format!("[{}]", short_time(line)), 12.0, Font::MONOSPACE, colors().faint) }
}

/// For texts that a list has hundreds of.
fn label<'a>(text: impl Into<Cow<'a, str>>, size: f32, font: Font, color: Color) -> Label<'a> {
    Label { text: text.into(), size, font, color, line_height: LINE, wrapping: text::Wrapping::default() }
}

/// A line without an author.
fn event<'a>(line: &'a Line, shown: &str, look: &Look<'a>) -> Element<'a, Message> {
    let spans = link_spans(shown).map(|span| span.font(ITALIC).to_static()).collect();
    let body = chat_text(spans, colors().faint);
    if look.client.compact {
        return container(row![dense_time(line), body].spacing(8)).padding([1, 12]).into();
    }
    let time = label(short_time(line), 10.0, Font::MONOSPACE, colors().faint);
    container(row![container(time).center_x(40), body].spacing(8).align_y(Center)).padding([4, 19]).into()
}

/// Stands for a message of an ignored person until `link` is clicked.
fn ignored<'a>(line: &'a Line, link: String, look: &Look<'a>) -> Element<'a, Message> {
    let nick = line.nick.as_deref().unwrap_or_default();
    let spans = vec![
        text::Span::new(format!("{} {nick} · ", t("Message from ignored user", "Wiadomość od ignorowanego użytkownika"))).font(ITALIC),
        text::Span::new(t("Show anyway", "Pokaż mimo to")).color(colors().link).link(link),
    ];
    let body = chat_text(spans, colors().faint);
    if look.client.compact {
        return container(row![dense_time(line), body].spacing(8)).padding([1, 12]).into();
    }
    container(row![space().width(40), body].spacing(8)).padding([4, 19]).into()
}

/// Opens the card of a person while the pointer rests on `content`.
fn person<'a>(content: impl Into<Element<'a, Message>>, person: Person, over: Option<&Over>) -> Element<'a, Message> {
    let mut content = container(content);
    let place = Over::Person(person.clone());
    if over == Some(&place) {
        content = content.id(PERSON_ID);
    }
    let area = mouse_area(content).on_right_press(Message::PersonMenu(person));
    area.on_enter(Message::Over(place.clone(), true)).on_exit(Message::Over(place, false)).into()
}

fn away_text(reason: &str) -> String {
    let away = t("Away", "Nieobecny");
    if reason.is_empty() { away.into() } else { format!("{away}: {reason}") }
}

/// The message that is answered, above the answer.
fn quote<'a>(reply: &'a Reply, number: i64) -> Element<'a, Message> {
    let line = |content: &'a str| text(content).size(12).line_height(text::LineHeight::Absolute(16.into())).wrapping(text::Wrapping::None);
    let preview = if reply.preview.is_empty() { t("Message from before", "Wcześniejsza wiadomość") } else { &reply.preview };
    let nick = (!reply.nick.is_empty()).then(|| line(&reply.nick).font(SEMIBOLD).color(colors().link));
    let height = if nick.is_some() { 32 } else { 16 };
    let content = column![].push(nick).push(line(preview).font(ITALIC).color(colors().muted));
    let content = row![bar(2, height, INDIGO.scale_alpha(0.8), border::radius(1)), container(content).width(Fill).clip(true)].spacing(8);
    let content = mouse_area(content).interaction(mouse::Interaction::Pointer).on_press(Message::ShowAnswered(number));
    container(content).padding(padding::bottom(4)).into()
}

/// `name` is what the author is called, and `continued` is for a message that belongs to the one above it.
fn message<'a>(line: &'a Line, number: i64, name: Option<&'a str>, continued: bool, look: &Look<'a>) -> Element<'a, Message> {
    let nick = line.nick.as_deref().unwrap_or_default();
    let name = name.unwrap_or(nick);
    let me = line.mention.then_some(look.me);
    let mut writer = markdown::Writer::new(&line.text, (&line.time, nick), me, look.client, look.media, look.revealed);
    let written = if line.deleted {
        text(&line.text).font(ITALIC).color(colors().faint).line_height(LINE).wrapping(WRAP).into()
    } else if line.action {
        writer.action(name)
    } else {
        writer.message()
    };
    let mut body = column![].width(Fill).push(line.reply.as_ref().map(|reply| quote(reply, number)));
    if writer.has_text || writer.links.is_empty() {
        body = body.push(written);
    }
    let media = look.media.into_iter();
    let previews: Vec<_> = media.flat_map(|media| writer.links.iter().filter_map(|link| preview(link, media, look.folds, look.client))).collect();
    let has_previews = !previews.is_empty();
    let kinds = look.reactions.map_or(&[][..], |chat| chat.of(nick, line.hash));
    let body = body.extend(previews).push((!kinds.is_empty()).then(|| chips(kinds, number, look)));

    let (content, padding) = if look.client.compact {
        let author = (!line.action).then(|| Label { wrapping: text::Wrapping::None, ..label(format!("<{name}>"), 14.0, SEMIBOLD, nick_color(nick)) });
        let author = author.map(|author| person(author, Person::Author(number), look.over));
        (row![dense_time(line)].push(author).push(body), padding::horizontal(12).vertical(1))
    } else if continued {
        (row![space().width(40), body], padding::horizontal(19).vertical(2))
    } else {
        let time = label(show_time(&line.time, look.client), 12.0, FONT, colors().muted);
        let mut header = row![].spacing(8).align_y(Center);
        if !line.action {
            let author = label(name, 14.0, SEMIBOLD, colors().title);
            header = header.push(person(author, Person::Author(number), look.over));
        }
        (row![person(avatar(nick, 40.0, look.session.face(nick)), Person::Avatar(number), look.over), column![header.push(time), body]], padding::horizontal(19).top(10).bottom(2))
    };
    let is_found = look.found == Some(number);
    let mark = if is_found || look.answered == Some(number) { Some(INDIGO) } else { line.mention.then_some(AMBER) };
    let mut base = container(content.spacing(8))
        .padding(padding)
        .width(Fill)
        .style(move |_| mark.map_or_else(container::Style::default, |color| container::background(color.scale_alpha(0.15))));
    if is_found {
        base = base.id(FOUND_ID);
    }
    let base = stack![base].push(mark.map(|color| bar(3, Fill, color, border::radius(0))));
    let time = (continued && !look.client.compact).then(|| {
        let time = label(short_time(line), 10.0, Font::MONOSPACE, colors().faint);
        let time = container(time).center_x(40);
        if has_previews { time.padding(padding::top(2)) } else { time.center_y(Fill) }
    });
    // Painted above the row, so it has to stay almost transparent.
    let above = container(time).padding(padding::left(19)).width(Fill).height(Fill).style(|_| container::background(colors().overlay));
    if !look.can_reply || line.deleted {
        return hover(base, above);
    }
    let answer = button(icon(REPLY, 14.0, colors().body)).padding(3).style(flat(Some(colors().solid), 4.0));
    let answer = answer.on_press(Message::Compose(Compose::Reply(Some(number))));
    let answer = tooltip(answer, tip_box(t("Reply", "Odpowiedz")), tooltip::Position::Left);
    let forward = look.client.forward.then(|| {
        let forward = button(icon(FORWARD, 14.0, colors().body)).padding(3).style(flat(Some(colors().solid), 4.0));
        let forward = forward.on_press(Message::Feature(features::Do::Forward(number)));
        tooltip(forward, tip_box(t("Forward to channel", "Przekaż na kanał")), tooltip::Position::Left)
    });
    let (image, color, label) = message_menu::bookmark_look(look.bookmarks.iter().any(|mark| mark.is(line)));
    let mark = button(icon(image, 14.0, color)).padding(3).style(flat(Some(colors().solid), 4.0)).on_press(Message::Bookmark(number));
    let mark = tooltip(mark, tip_box(label), tooltip::Position::Left);
    let react = look.can_react.then(|| {
        let react = button(icon(SMILE, 14.0, colors().body)).padding(3).style(flat(Some(colors().solid), 4.0));
        let react = react.on_press(Message::Feature(crate::features::Do::Reactions(number)));
        tooltip(react, tip_box(t("Add reaction", "Dodaj reakcję")), tooltip::Position::Left)
    });
    hover(base, stack![above, container(row![].push(react).push(mark).push(forward).push(answer).spacing(4)).align_right(Fill).padding([1, 19])])
}

/// The reactions below a message. Clicking one adds ours or takes it back.
fn chips<'a>(kinds: &'a [reactions::Kind], number: i64, look: &Look<'a>) -> Element<'a, Message> {
    let chips = kinds.iter().map(|(emoji, nicks)| {
        let is_ours = reactions::has(nicks, look.me);
        let (color, line) = if is_ours { (colors().link, INDIGO) } else { (colors().body, colors().line) };
        let content = row![text(emoji).size(13), text(nicks.len()).size(12).color(color)].spacing(4).align_y(Center);
        let chip = button(content).padding([2, 8]).style(move |_, status| {
            let line = if status == motion::Status::Active || is_ours { line } else { colors().outline };
            motion::Style {
                background: Some(if is_ours { INDIGO.scale_alpha(0.15) } else { colors().card }.into()),
                border: border::rounded(12).width(1).color(line),
                ..motion::Style::default()
            }
        });
        let chip = chip.on_press_maybe(look.can_react.then(|| Message::Feature(crate::features::Do::React(number, emoji.clone()))));
        tooltip(chip, tip_box(nicks.join(", ")), tooltip::Position::Top).into()
    });
    container(row(chips).spacing(4).wrap()).padding(padding::top(4)).into()
}

/// Whether the settings allow to look what is behind this link.
fn previews(link: &str, client: &Client) -> bool {
    client.pages || !matches!(media::kind(link), Kind::Unknown | Kind::Tweet(_))
}

/// What is behind a link, below its message. Downloads only when it comes close to the visible part.
fn preview<'a>(link: &'a str, media: &'a Media, folds: bool, client: &Client) -> Option<Element<'a, Message>> {
    let kind = media::kind(link);
    let source = if let Kind::YouTube(source) | Kind::Tweet(source) = &kind { source.clone() } else { link.to_string() };
    let state = media.get(&source);
    // Clicking changes how an image starts.
    let is_folded = media.folded.contains(link) != folds;
    let content = match (state, &kind) {
        // Not downloaded until it is unfolded.
        (None, Kind::Image) if is_folded => return Some(container(folded(link)).padding(padding::top(6)).into()),
        // Its address says enough, so nothing is downloaded.
        (_, Kind::Video) => return Some(container(film(link)).padding(padding::top(6)).into()),
        (Some(State::Ready(Content::Video)), _) => film(link),
        (Some(State::Ready(Content::Picture(picture))), Kind::YouTube(_)) => youtube(link, Some(picture)),
        (_, Kind::YouTube(_)) => youtube(link, None),
        (Some(State::Ready(Content::Picture(_)) | State::Dropped(..)), _) if is_folded => folded(link),
        (Some(State::Ready(Content::Picture(picture))), _) => {
            let shown = zoomable(card(Show(picture), Color::TRANSPARENT), link);
            let fold = button(icon(CHEVRON_DOWN, 14.0, Color::WHITE)).padding(6).style(flat(Some(Color::BLACK.scale_alpha(0.6)), 6.0));
            let fold = tooltip(fold.on_press_with(move || Message::FoldImage(link.into())), tip_box(t("Collapse image", "Zwiń obraz")), tooltip::Position::Left);
            hover(shown, container(fold).align_right(Fill).padding(8))
        }
        (Some(State::Dropped(size, _)), _) => waiting(size.width, size.height),
        (Some(State::Ready(Content::Page(page))), _) => website(link, page, media),
        (Some(State::Ready(Content::Tweet(tweet))), _) => tweet_card(link, tweet, media, client),
        (Some(State::Ready(Content::Nothing)), _) => return None,
        (None | Some(State::Loading), Kind::Image) => waiting(280.0, 160.0),
        // Nothing to see until it is known what this is.
        (None | Some(State::Loading), _) => return Some(when_seen(space().width(1).height(1), source, state, media)),
    };
    Some(container(when_seen(content, source, state, media)).padding(padding::top(6)).into())
}

/// Reports that the content came close to the visible part, also again after it was dropped, and that it went away.
fn when_seen<'a>(content: impl Into<Element<'a, Message>>, source: String, state: Option<&State>, media: &Media) -> Element<'a, Message> {
    let key = (media.turn, source.clone(), matches!(state, None | Some(State::Dropped(..))));
    let hidden = Message::Hidden(source.clone());
    sensor(content).on_show(move |_| Message::Preview(source.clone())).on_hide(hidden).anticipate(800).key(key).into()
}

/// A frame around a picture, whose corners are already round.
fn card<'a>(content: impl Into<Element<'a, Message>>, color: Color) -> container::Container<'a, Message> {
    container(content).padding(1).style(move |_| container::background(color).border(border::rounded(8).width(1).color(colors().edge)))
}

fn waiting<'a>(width: f32, height: f32) -> Element<'a, Message> {
    card(container(icon(IMAGE, 24.0, colors().faint)).center_x(width).center_y(height), colors().card).into()
}

/// An image folded to its name.
fn folded(link: &str) -> Element<'_, Message> {
    let name = container(text(file_name(link)).size(12).font(SEMIBOLD).color(colors().strong).wrapping(text::Wrapping::None)).max_width(180).clip(true);
    let show = row![text(t("Show", "Pokaż")).size(12).font(MEDIUM).color(colors().link), icon(CHEVRON_DOWN, 14.0, colors().link)].spacing(4).align_y(Center);
    let content = row![icon(IMAGE, 16.0, colors().link), name, show].spacing(10).align_y(Center);
    button(content).padding(10).style(flat(Some(colors().card), 8.0)).on_press_with(move || Message::FoldImage(link.into())).into()
}

/// The thumbnail of a film on YouTube, which opens in the browser.
fn youtube<'a>(link: &'a str, thumbnail: Option<&'a Picture>) -> Element<'a, Message> {
    let play = container(icon(PLAY_SOLID, 20.0, Color::WHITE)).center_x(64).center_y(44);
    let play = play.style(|_| container::background(color!(0xdc2626)).border(border::rounded(12)));
    let mut layers = stack![space().width(VIDEO.width).height(VIDEO.height)];
    if let Some(picture) = thumbnail {
        layers = layers.push(container(Show(picture)).center(Fill));
        layers = layers.push(container(space()).width(Fill).height(Fill).style(|_| container::background(Color::BLACK.scale_alpha(0.2)).border(border::rounded(8))));
    }
    mouse_area(card(layers.push(container(play).center(Fill)), Color::BLACK))
        .interaction(mouse::Interaction::Pointer)
        .on_press(Message::Link(link.into()))
        .into()
}

/// A video file, which opens in the browser.
fn film(link: &str) -> Element<'_, Message> {
    let name = file_name(link);
    let ending = name.rsplit_once('.').map_or("VIDEO".to_string(), |(_, ending)| ending.to_uppercase());
    let badge = container(text(ending).size(10).font(Font::MONOSPACE).color(colors().body)).padding([2, 6]);
    let badge = badge.style(|_| container::background(colors().line).border(border::rounded(4)));
    let name = container(text(name).size(12).font(MEDIUM).color(colors().strong).wrapping(text::Wrapping::None)).width(Fill).clip(true);
    let play = container(icon(PLAY_SOLID, 24.0, Color::WHITE)).center(56).style(|_| container::background(INDIGO).border(border::rounded(28)));
    let content = column![
        row![name, badge].spacing(8).align_y(Center),
        container(play).center(Fill),
        text(t("Click to play in the browser", "Kliknij, aby odtworzyć w przeglądarce")).size(11).color(colors().muted),
    ];
    let content = container(content).width(VIDEO.width).height(VIDEO.height).padding(12);
    mouse_area(card(content, colors().code)).interaction(mouse::Interaction::Pointer).on_press(Message::Link(link.into())).into()
}

/// The card of a web page.
fn website<'a>(link: &'a str, page: &'a Page, media: &'a Media) -> Element<'a, Message> {
    let site = row![icon(GLOBE, 14.0, colors().muted), text(&page.site).size(11).font(MEDIUM).color(colors().muted).wrapping(WRAP)].spacing(6).align_y(Center);
    let mut content = column![site].spacing(8);
    if !page.title.is_empty() {
        let title = text(&page.title).font(SEMIBOLD).color(colors().link).line_height(LINE).wrapping(WRAP);
        content = content.push(mouse_area(title).interaction(mouse::Interaction::Pointer).on_press(Message::Link(link.into())));
    }
    if !page.description.is_empty() {
        let line = 19.0;
        let description = text(&page.description).size(12).color(colors().body).line_height(text::LineHeight::Absolute(line.into())).wrapping(WRAP);
        content = content.push(container(description).max_height(3.0 * line).clip(true));
    }
    if let Some(image) = &page.image {
        content = content.extend(attached(image, media, 220.0, |picture| zoomable(picture, image)));
    }
    let content = container(content).padding(14).width(Fill);
    let mark = container(space()).width(4).height(Fill).style(|_| container::background(INDIGO).border(border::rounded(border::left(6))));
    let style = |_: &Theme| container::background(colors().card).border(border::rounded(6).width(1).color(colors().edge));
    container(stack![container(content).padding(padding::left(4)), mark]).max_width(media::PREVIEW.width).style(style).into()
}

/// The picture of a card, at most this high.
fn attached<'a>(image: &str, media: &'a Media, height: f32, dress: impl Fn(Element<'a, Message>) -> Element<'a, Message>) -> Option<Element<'a, Message>> {
    let state = media.get(image);
    let picture = match state {
        Some(State::Ready(Content::Picture(picture))) => dress(container(Show(picture)).max_height(height).into()),
        Some(State::Ready(_)) => return None,
        Some(State::Dropped(size, _)) => space().width(size.width).height(size.height.min(height)).into(),
        _ => space().width(1).height(120).into(),
    };
    Some(when_seen(picture, image.to_string(), state, media))
}

/// A tweet, much like X shows it on other sites.
fn tweet_card<'a>(link: &'a str, tweet: &'a Tweet, media: &'a Media, client: &Client) -> Element<'a, Message> {
    let opens = |content: Element<'a, Message>| mouse_area(content).interaction(mouse::Interaction::Pointer).on_press(Message::Link(link.into())).into();
    let avatar = tweet.avatar.as_ref().and_then(|avatar| match media.get(avatar) {
        Some(State::Ready(Content::Picture(picture))) => Some(when_seen(Show(picture), avatar.clone(), media.get(avatar), media)),
        Some(State::Ready(_)) => None,
        state => Some(when_seen(space().width(AVATAR).height(AVATAR), avatar.clone(), state, media)),
    });
    let author = column![
        text(&tweet.name).font(BOLD).color(colors().title).wrapping(WRAP),
        text(format!("@{}", tweet.handle)).size(12).color(colors().muted).wrapping(WRAP),
    ];
    let header = row![].push(avatar).push(author.width(Fill)).push(icon(X_LOGO, 18.0, colors().title)).spacing(10);
    let mut content = column![opens(header.into())].spacing(10);
    if !tweet.text.is_empty() {
        content = content.push(opens(text(&tweet.text).color(colors().strong).line_height(LINE).wrapping(WRAP).into()));
    }
    if let Some(image) = &tweet.image {
        content = content.extend(attached(image, media, media::PREVIEW.height, |picture| {
            if !tweet.is_video {
                return zoomable(picture, image);
            }
            let play = container(icon(PLAY_SOLID, 22.0, Color::WHITE)).center(52);
            let play = play.style(|_| container::background(color!(0x1d9bf0)).border(border::rounded(26).width(3).color(Color::WHITE)));
            opens(stack![picture, container(play).center(Fill)].into())
        }));
    }
    let count = |image, color, count| row![icon(image, 14.0, color), text(short_count(count)).size(12).font(MEDIUM).color(colors().muted)].spacing(6).align_y(Center);
    let time = chrono::DateTime::from_timestamp(tweet.time, 0).map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string());
    let footer = row![
        text(show_time(&time.unwrap_or_default(), client)).size(12).color(colors().muted).width(Fill),
        count(HEART, ROSE, tweet.likes),
        count(REPLIES, color!(0x1d9bf0), tweet.replies),
    ];
    let content = container(content.push(footer.spacing(14).align_y(Center))).padding(14).width(Fill);
    let style = |_: &Theme| container::background(colors().card).border(border::rounded(12).width(1).color(colors().line));
    content.max_width(media::PREVIEW.width).style(style).into()
}

/// `33675` as `33.7K`.
fn short_count(count: u64) -> String {
    let (unit, name) = if count < 1000 { return count.to_string() } else if count < 1_000_000 { (1000, "K") } else { (1_000_000, "M") };
    let tenths = (count + unit / 20) / (unit / 10);
    if tenths % 10 == 0 || tenths >= 1000 { format!("{}{name}", tenths / 10) } else { format!("{}.{}{name}", tenths / 10, tenths % 10) }
}

/// Makes an image open in full size.
fn zoomable<'a>(image: impl Into<Element<'a, Message>>, link: &str) -> Element<'a, Message> {
    mouse_area(image).interaction(mouse::Interaction::ZoomIn).on_press(Message::View(link.into())).into()
}

impl Viewer {
    fn view(&self) -> Element<'_, Message> {
        let action = |image, label, message| {
            let button = button(icon(image, 16.0, colors().title)).padding(9).style(flat(Some(colors().line), 17.0)).on_press(message);
            tooltip(button, tip_box(label), tooltip::Position::Bottom)
        };
        let saved = text(self.saved.as_deref().unwrap_or_default()).size(12).color(Color::WHITE).wrapping(WRAP);
        let actions = row![
            container(saved).width(Fill),
            action(DOWNLOAD, t("Save image", "Zapisz obraz"), Message::SaveImage),
            action(COPY, t("Copy link", "Kopiuj link do obrazu"), Message::CopyLink),
            action(EXTERNAL, t("Open in browser", "Otwórz w przeglądarce"), Message::Link(self.url.clone())),
            action(X, t("Close", "Zamknij"), Message::Cancel),
        ];
        let content: Element<'_, Message> = match &self.content {
            Some(Content::Picture(picture)) => opaque(Show(picture)),
            Some(_) => text(t("Failed to load image", "Nie udało się wczytać obrazu")).color(Color::WHITE).into(),
            None => text(t("Loading…", "Wczytywanie…")).color(Color::WHITE).into(),
        };
        let content = column![actions.spacing(8).align_y(Center), container(content).center(Fill)].spacing(12);
        let backdrop = container(content).padding(16).width(Fill).height(Fill).style(|_| container::background(Color::BLACK.scale_alpha(0.9)));
        opaque(mouse_area(backdrop).on_press(Message::Cancel))
    }
}

/// The start of a conversation.
fn welcome(buffer: &Buffer) -> Element<'_, Message> {
    let name = title(&buffer.name);
    let mut content = column![].spacing(8);
    let (heading, start) = if is_channel(&buffer.name) {
        let circle = container(icon(HASH, 48.0, colors().title)).center(75).style(|_| container::background(colors().line).border(border::rounded(38)));
        content = content.push(circle);
        if polish() {
            (format!("Witaj na #{name}"), format!("To początek kanału #{name}."))
        } else {
            (format!("Welcome to #{name}"), format!("This is the beginning of the #{name} channel."))
        }
    } else if polish() {
        (name.to_string(), format!("To początek Twojej rozmowy z {name}."))
    } else {
        (name.to_string(), format!("This is the beginning of your conversation with {name}."))
    };
    let content = content.push(text(heading).size(30).font(BOLD).color(colors().title).wrapping(WRAP)).push(text(start).color(colors().muted).line_height(LINE).wrapping(WRAP));
    container(content).padding(padding::horizontal(16).bottom(16)).into()
}

/// Only that of the open conversation can be looked for.
fn divider<'a>(is_focused: bool) -> Element<'a, Message> {
    let label = row![bar(6, 6, Color::WHITE, border::radius(3)), text(t("NEW MESSAGES", "NOWE WIADOMOŚCI")).size(10).line_height(text::LineHeight::Absolute(14.into())).font(BOLD).color(Color::WHITE)];
    let pill = container(label.spacing(6).align_y(Center)).padding([2, 10]).style(|_| container::background(NEW).border(border::rounded(10)));
    container(row![bar(Fill, 1, NEW.scale_alpha(0.7), border::radius(0)), pill].spacing(8).align_y(Center)).id(if is_focused { NEW_ID } else { "other new" }).padding([12, 16]).into()
}

/// System lines are kept in English, as in the Tauri client, and translated when shown.
fn system_text(text: &str, polish: bool) -> String {
    const RULES: [(&str, &str); 12] = [
        ("{} has joined", "{} dołączył do kanału"),
        ("{} has left ({})", "{} opuścił kanał ({})"),
        ("{} has left", "{} opuścił kanał"),
        ("{} has quit ({})", "{} rozłączył się ({})"),
        ("{} has quit", "{} rozłączył się"),
        ("{} cleared the topic", "{} wyczyścił temat"),
        ("{} changed the topic to: {}", "{} zmienił temat na: {}"),
        ("{} was kicked from {} by {} ({})", "{} został wyrzucony z {} przez {} ({})"),
        ("{} was kicked from {} by {}", "{} został wyrzucony z {} przez {}"),
        ("{} set mode: {}", "{} ustawia tryb: {}"),
        ("{} is now known as {}", "{} jest teraz znany jako {}"),
        ("Channel {} modes: {}", "Tryby kanału {}: {}"),
    ];
    let translated = RULES.iter().filter(|_| polish).find_map(|(en, pl)| {
        let values = capture(text, en)?;
        let mut parts = pl.split("{}");
        let first = parts.next()?.to_string();
        Some(values.iter().zip(parts).fold(first, |out, (value, part)| out + value + part))
    });
    translated.unwrap_or_else(|| text.to_string())
}

/// The parts of `text` standing where `pattern` has `{}`, when it matches.
fn capture<'a>(text: &'a str, pattern: &str) -> Option<Vec<&'a str>> {
    let (start, rest) = pattern.split_once("{}")?;
    let mut text = text.strip_prefix(start)?;
    let mut values = Vec::new();
    let mut literals = rest.split("{}").peekable();
    while let Some(literal) = literals.next() {
        let (value, left) = if literals.peek().is_none() { (text.strip_suffix(literal)?, "") } else { text.split_once(literal)? };
        values.push(value);
        text = left;
    }
    Some(values)
}

fn icon<'a>(image: &'static [u8], size: f32, color: Color) -> Element<'a, Message> {
    svg(Handle::from_memory(image)).width(size).height(size).style(move |_, _| svg::Style { color: Some(color) }).into()
}

/// The picture someone shared, or a coloured one.
fn avatar<'a>(name: &str, size: f32, face: Option<&'a Picture>) -> Element<'a, Message> {
    if let Some(face) = face {
        return container(Show(face)).width(size).height(size).into();
    }
    let color = avatar_color(name);
    container(icon(USER, size / 2.0, Color::WHITE))
        .center(size)
        .style(move |_| container::background(color).border(border::rounded(size / 2.0)))
        .into()
}

/// `hsl(hue, 60%, 46%)`.
fn avatar_color(name: &str) -> Color {
    hsl(avatar_hue(name) as f32, 0.46)
}

/// The colour of a name in the compact layout, darker on a white background so it can be read.
fn nick_color(nick: &str) -> Color {
    let hash = nick.to_lowercase().encode_utf16().fold(0i32, |hash, unit| hash.wrapping_mul(31).wrapping_add(i32::from(unit)));
    let is_light = colors().chat.relative_luminance() > 0.5;
    hsl((hash.unsigned_abs() % 360) as f32, if is_light { 0.3 } else { 0.55 })
}

/// A colour with a saturation of 60%.
fn hsl(hue: f32, light: f32) -> Color {
    let range = 0.6 * light.min(1.0 - light);
    let channel = |n: f32| {
        let k = (n + hue / 30.0) % 12.0;
        light - range * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
    };
    Color::from_rgb(channel(0.0), channel(8.0), channel(4.0))
}

/// The same hue as `getAvatarBgStyle` in `user-avatar.tsx`, where only the shift wraps to 32 bits.
fn avatar_hue(name: &str) -> i64 {
    let hash = name.encode_utf16().fold(0i64, |hash, unit| i64::from(unit) + (i64::from((hash as i32) << 5) - hash));
    hash.abs() % 360
}

fn badge<'a>(count: usize, mentioned: bool) -> Element<'a, Message> {
    let label = if count > 99 { "99+".to_string() } else { count.to_string() };
    container(text(label).size(10).font(BOLD).color(Color::WHITE))
        .padding([2, 6])
        .style(move |_| container::background(if mentioned { ROSE } else { INDIGO }).border(border::rounded(10)))
        .into()
}

fn caption<'a>(label: String) -> Element<'a, Message> {
    text(label.to_uppercase()).size(12).font(SEMIBOLD).color(colors().muted).wrapping(text::Wrapping::None).into()
}

/// The heading of a list with a button that adds to it.
fn section<'a>(label: String, action_label: &'static str, action: Option<Message>) -> Element<'a, Message> {
    let add = tip(button(icon(PLUS, 16.0, colors().muted)).padding(2).style(flat(None, 4.0)).on_press_maybe(action), action_label);
    container(row![container(caption(label)).width(Fill).clip(true), add].align_y(Center)).padding([6, 0]).into()
}

/// A plain filled rectangle: a line, a dot or a marker.
fn bar<'a>(width: impl Into<Length>, height: impl Into<Length>, color: Color, radius: border::Radius) -> Element<'a, Message> {
    container(space())
        .width(width)
        .height(height)
        .style(move |_| container::background(color).border(border::rounded(radius)))
        .into()
}

/// Adds a label shown when the pointer rests on an icon.
fn tip<'a>(content: impl Into<Element<'a, Message>>, label: &'a str) -> Element<'a, Message> {
    tooltip(content, tip_box(label), tooltip::Position::Right).into()
}

fn tip_box<'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    container(text(label).size(12).font(SEMIBOLD).color(colors().title))
        .padding([6, 12])
        .style(|_| container::background(colors().menu).border(border::rounded(6).width(1).color(colors().line)))
        .into()
}

fn round_button<'a>(content: impl Into<Element<'a, Message>>, selected: bool, ring: bool) -> motion::Button<'a, Message> {
    button(container(content).center(Fill)).width(48).height(48).padding(0).style(move |_, status| {
        let active = selected || matches!(status, motion::Status::Hovered | motion::Status::Pressed);
        motion::Style {
            background: Some(if active { colors().solid } else { colors().round }.into()),
            border: border::rounded(if active { 16 } else { 24 }).width(if ring { 2 } else { 0 }).color(INDIGO),
            ..motion::Style::default()
        }
    })
}

/// A button without a frame that lights up under the pointer.
fn flat(background: Option<Color>, radius: f32) -> impl Fn(&Theme, motion::Status) -> motion::Style {
    move |_, status| {
        let hovered = matches!(status, motion::Status::Hovered | motion::Status::Pressed);
        motion::Style {
            background: background.or(hovered.then(|| colors().solid.scale_alpha(0.35))).map(Background::from),
            border: border::rounded(radius),
            ..motion::Style::default()
        }
    }
}

fn filled(color: Color, label: Color) -> impl Fn(&Theme, motion::Status) -> motion::Style {
    move |_, status| {
        let faded = !matches!(status, motion::Status::Active);
        motion::Style {
            background: Some(if faded { color.scale_alpha(0.8) } else { color }.into()),
            text_color: label,
            border: border::rounded(4),
            ..motion::Style::default()
        }
    }
}

fn primary(label: &str) -> motion::Button<'_, Message> {
    button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(INDIGO, Color::WHITE))
}

fn secondary(label: &str) -> motion::Button<'_, Message> {
    button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(colors().line, colors().title))
}

/// A dark button with a frame.
fn outlined(_: &Theme, status: motion::Status) -> motion::Style {
    let hovered = matches!(status, motion::Status::Hovered | motion::Status::Pressed);
    motion::Style {
        background: Some(colors().input.into()),
        text_color: colors().strong,
        border: border::rounded(4).width(1).color(if hovered { colors().accent } else { colors().line }),
        ..motion::Style::default()
    }
}

fn cancel<'a>() -> motion::Button<'a, Message> {
    secondary(t("Cancel", "Anuluj")).on_press(Message::Cancel)
}

fn field<'a>(hint: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).padding(10).style(|_, status| input_style(matches!(status, text_input::Status::Focused { .. })))
}

/// Fields in use have a line of the accent colour at the bottom, as in Windows 11.
fn field_background(focused: bool) -> Background {
    if !focused {
        return colors().input.into();
    }
    // Measured in parts of the height, which is about 38 pixels.
    let line = 0.945;
    let gradient = iced::gradient::Linear::new(std::f32::consts::PI).add_stop(0.0, colors().input).add_stop(line, colors().input);
    gradient.add_stop(line + 0.001, colors().accent).add_stop(1.0, colors().accent).into()
}

fn input_style(focused: bool) -> text_input::Style {
    text_input::Style {
        background: field_background(focused),
        border: border::rounded(4).width(1).color(colors().line),
        icon: colors().muted,
        placeholder: colors().muted,
        value: colors().title,
        selection: INDIGO.scale_alpha(0.6),
    }
}

fn scroll<'a>(content: impl Into<Element<'a, Message>>) -> scrollable::Scrollable<'a, Message> {
    scrollable(as_one_area(content))
        .auto_scroll(true)
        .direction(Direction::Vertical(Scrollbar::new().width(8).scroller_width(6)))
        .style(|_, status| scroll_style(status, None))
        .width(Fill)
}

fn scroll_style(status: scrollable::Status, rail: Option<Color>) -> scrollable::Style {
    let held = matches!(
        status,
        scrollable::Status::Hovered { is_vertical_scrollbar_hovered: true, .. }
            | scrollable::Status::Dragged { is_vertical_scrollbar_dragged: true, .. }
    );
    let rail = Rail {
        background: rail.map(Background::from),
        border: border::rounded(6),
        scroller: Scroller { background: if held { colors().scroller } else { colors().scroller.scale_alpha(0.6) }.into(), border: border::rounded(6) },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::AutoScroll {
            background: colors().menu.into(),
            border: border::rounded(20).width(1).color(colors().line),
            shadow: Shadow::default(),
            icon: colors().title,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avatars_have_the_same_hue_as_in_the_react_client() {
        // Expected values computed with getAvatarBgStyle in Node.
        let hues = ["user0", "user13", "bench", "Zażółć", "averyveryverylongnick_123"].map(avatar_hue);
        assert_eq!(hues, [165, 99, 152, 61, 101]);
        assert_eq!(avatar_color("bench").into_rgba8(), [47, 188, 122, 255]);
    }

    #[test]
    fn large_counts_are_short() {
        assert_eq!([7, 999, 1000, 2389, 33_675, 324_000, 5_087_367].map(short_count), ["7", "999", "1K", "2.4K", "33.7K", "324K", "5.1M"]);
    }

    #[test]
    fn system_lines_are_translated_only_when_recognised() {
        let polish = |text| system_text(text, true);
        assert_eq!(polish("bob has joined"), "bob dołączył do kanału");
        assert_eq!(polish("bob has quit (Ping (60 s))"), "bob rozłączył się (Ping (60 s))");
        assert_eq!(polish("bob was kicked from #a by al (no by reason)"), "bob został wyrzucony z #a przez al (no by reason)");
        assert_eq!(polish("bob set mode: #a +o al"), "bob ustawia tryb: #a +o al");
        assert_eq!(polish("Welcome to the network"), "Welcome to the network");
        assert_eq!(system_text("bob has joined", false), "bob has joined");
    }

    #[test]
    fn notifications_name_the_sender_and_then_count() {
        let mut alert = Alert { chat: "#luna".into(), sender: "ala".into(), text: "hej\u{7} me".into(), mention: true };
        let title = |alert: &Alert, count| popup_text_in(alert, count, true).0;
        assert_eq!(popup_text_in(&alert, 1, true), ("ala (#luna)".into(), "hej me".into()));
        assert_eq!(popup_text_in(&alert, 3, false), ("#luna (3 new messages)".into(), "ala: hej me".into()));
        assert_eq!(title(&alert, 22), "#luna (22 nowe wiadomości)");
        assert_eq!(title(&alert, 12), "#luna (12 nowych wiadomości)");
        assert_eq!(title(&alert, 5), "#luna (5 nowych wiadomości)");
        alert.chat = "ala".into();
        assert_eq!(title(&alert, 1), "ala (Prywatna wiadomość)");
    }

    #[test]
    fn messages_group_by_author_within_five_minutes() {
        let line = |time: &str, nick: Option<&str>| Line {
            time: format!("2026-12-29 {time}"),
            nick: nick.map(Into::into),
            text: String::new(),
            action: false,
            mention: false,
            ignored: false,
            id: None,
            hash: 0, deleted: false, reply: None,
        };
        assert!(continues(&line("23:00:00", Some("Al")), &line("23:04:59", Some("al"))));
        assert!(!continues(&line("23:00:00", Some("al")), &line("23:05:00", Some("al"))));
        assert!(!continues(&line("23:00:00", Some("al")), &line("23:00:01", Some("bob"))));
        assert!(!continues(&line("23:00:00", None), &line("23:00:01", None)));
        let client = Client { dates: crate::servers::Dates::European, ..Client::default() };
        assert_eq!((show_time("2026-12-09 16:46:12", &client).as_str(), show_time("?", &client).as_str()), ("09.12.2026 16:46", "?"));
    }
}
