//! The interface. Sizes, colours and texts follow the React client (`src/components`, `src/locales`).

mod changelog;
mod channels;
mod composer;
mod controls;
mod dialogs;
mod features;
mod form;
mod markdown;
mod message;
mod message_menu;
mod notes;
mod palette;
mod person;
mod preview;
mod quick;
mod raw_log;
mod search;
mod settings;
mod widgets;

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::LazyLock;
use std::time::Instant;

use chrono::{NaiveDateTime, TimeDelta};
use iced::font::{Style, Weight};
use iced::overlay::menu;
use iced::widget::scrollable::{Direction, Rail, Scrollbar, Scroller};
use iced::widget::svg::Handle;
use iced::widget::{
    checkbox, column, container, hover, mouse_area, opaque, pane_grid, pick_list, responsive, rich_text, row, scrollable, sensor, space,
    stack, svg, text, text_input, tooltip, PaneGrid,
};
use iced::{
    border, color, mouse, padding, Background, Border, Center, Color, Element, Fill, FillPortion, Font, Length, Point, Settings, Shadow,
    Size, Theme,
};

use crate::alerts::{Alert, Channels, Rules, Scope, Tone};
use crate::bookmarks::Bookmark;
use crate::channels::Do;
use crate::chat_text::ChatText;
use crate::composer::Compose;
use crate::drag::draggable;
use crate::label::Label;
use crate::link::{self, split_links};
use crate::media::{self, file_name, Content, Kind, Media, Page, Picture, State, Tweet, AVATAR, VIDEO};
use crate::model::{is_channel, Buffer, Line, SERVER};
use crate::motion::{self, button, Paint, Shown};
use crate::on_hover::on_hover;
use crate::picture::Show;
use crate::reactions;
use crate::repaint::{as_log, as_one_area, as_rows, unseen};
use crate::reply::{self, Reply};
use crate::servers::{Client, Colors, Motd, Names, Status};
use crate::tiles;
use crate::{dates, events, update};
use crate::{
    App, Card, Link, Message, Offer, Over, Panel, Person, Prompt, Rule, Session, Viewer, FOUND_ID, LINES_ID, NEW_ID, PERSON_ID, PROMPT_ID,
};

use controls::*;
use dialogs::*;
pub use markdown::SPOILER;
pub use message::hidden_key;
use message::*;
use palette::colors;
use preview::*;
use widgets::*;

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
    TERMINAL = "terminal";
    TILES = "layout-grid";
    SEARCH = "search";
    SERVERS = "server";
    SETTINGS = "settings";
    SMILE = "smile";
    SPARKLES = "sparkles";
    STICKY_NOTE = "sticky-note";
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
        iced::theme::Palette {
            background: colors().chat,
            text: colors().body,
            primary: INDIGO,
            success: EMERALD,
            warning: AMBER,
            danger: ROSE,
        },
    )
}

impl App {
    /// A minimized window is not built, which would be most of the work for a new message.
    pub fn view(&self) -> Element<'_, Message> {
        if !self.minimized {
            return stack![self.window()].into();
        }
        // It has a size again before the app is told, and must not be empty then.
        responsive(|size| if size.width > 0.0 { self.window() } else { unseen() }).into()
    }

    fn window(&self) -> Element<'_, Message> {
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
        layers = layers
            .push(self.card.as_ref().zip(session).map(|(card, session)| responsive(move |window| self.person_card(session, card, window))));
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
        } else if let Some(window) = &self.notes.window {
            layers = layers.push(sheet(notes::view(&self.notes, window, &self.client, &self.revealed), true));
            layers = layers.push(self.link.as_ref().map(|link| dialog(link.view(), true)));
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
        } else if let Some(session) = session.filter(|_| self.shows_raw_log) {
            layers = layers.push(sheet(raw_log::view(session), true));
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
        let add =
            tip(round_button(icon(PLUS, 25.0, EMERALD), false, false).on_press(Message::AddServer), t("Add a server", "Dodaj serwer"));

        let mut servers = column![].spacing(12).padding(padding::top(10));
        for (index, session) in self.sessions.iter().enumerate() {
            let selected = index == self.active;
            let unread: usize = session.model.buffers.values().map(|buffer| buffer.unread).sum();
            let mentioned = session.model.buffers.values().any(|buffer| buffer.mentioned);
            let online = session.sender.is_some();
            let name = session.server.title();
            let initials: String = name.trim_start_matches("irc.").chars().take(2).flat_map(char::to_uppercase).collect();
            let initials = text(initials).size(16).font(SEMIBOLD).color(if online { colors().title } else { colors().faint });
            let mark = if selected {
                36.0
            } else if unread > 0 {
                10.0
            } else {
                0.0
            };
            let image = match &session.logo {
                Some([round, square]) => {
                    button(Show(if selected { square } else { round })).padding(0).style(flat(Some(Color::TRANSPARENT), 0.0))
                }
                None => round_button(initials, selected, unread > 0),
            };
            let entry =
                row![bar(4, mark, colors().title, border::right(4)), space().width(8), tip(image.on_press(Message::Select(index)), name),]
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
        let mut people =
            column(people.into_iter().map(|(key, buffer)| self.conversation(key, buffer, *key == session.model.active))).spacing(4);
        // In the order they were joined or entered in the settings.
        channels.sort_by_key(|(place, _)| *place);
        let channels = column(channels.into_iter().map(|(_, entry)| entry)).spacing(4);
        let server = &session.model.buffers[SERVER];
        let messages = row![
            icon(SCROLL, 16.0, colors().muted),
            text(t("Server messages", "Wiadomości serwera")).size(12).font(SEMIBOLD).color(if server.unread > 0 {
                colors().title
            } else {
                colors().body
            })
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
            section(
                t("Text channels", "Kanały tekstowe").into(),
                t("Join channel", "Dołącz do kanału"),
                connected.then_some(Message::Prompt(true))
            ),
            channels,
        ];
        let split = container(bar(Fill, 1, colors().line, border::radius(0))).padding([4, 12]);
        let private = format!("{} ({count})", t("Private messages", "Wiadomości prywatne"));
        let bottom = column![
            container(section(private, t("Start private message", "Rozpocznij prywatną wiadomość"), Some(Message::Prompt(false))))
                .padding([4, 12]),
            scroll(container(people).padding(padding::horizontal(12).bottom(8))),
        ];
        column![scroll(container(top).padding([0, 12])).height(Fill), split, container(bottom).max_height(height / 2.0)].into()
    }

    fn sidebar<'a>(&'a self, session: &'a Session) -> Element<'a, Message> {
        let title = row![
            container(text(session.server.title()).size(16).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None))
                .width(Fill)
                .clip(true),
            icon(CHEVRON_DOWN, 20.0, colors().title),
        ]
        .height(Fill)
        .align_y(Center);
        let header = button(title).width(Fill).height(46).padding([0, 12]).style(flat(None, 0.0)).on_press(Message::Menu);

        let mut panel =
            column![header, bar(Fill, 2, colors().edge, border::radius(0)), responsive(move |size| self.chats(session, size.height)),];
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
            icon(
                HASH,
                20.0,
                if selected {
                    colors().body
                } else if unread {
                    colors().link
                } else if muted {
                    colors().faint
                } else {
                    colors().muted
                },
            )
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
                let dot = container(bar(8, 8, color, border::radius(4)))
                    .padding(2)
                    .style(|_| container::background(colors().side).border(border::rounded(6)));
                container(dot).align_right(28).align_bottom(28)
            });
            stack![face].push(dot).into()
        };
        let crossed = muted && !selected && !unread;
        let span = text::Span::<(), Font>::new(title(&buffer.name)).strikethrough(crossed);
        let name = rich_text([span])
            .font(if unread { BOLD } else { SEMIBOLD })
            .color(if selected || unread {
                colors().title
            } else if muted {
                colors().faint
            } else {
                colors().muted
            })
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
            tip(
                button(icon(image, 16.0, colors().body))
                    .padding(2)
                    .style(flat(Some(colors().solid), 4.0))
                    .on_press_with(move || message(key.into())),
                label,
            )
        };
        let mut actions = row![].spacing(4);
        if channel {
            let label = if muted { t("Unmute channel", "Włącz powiadomienia kanału") } else { t("Mute channel", "Wycisz kanał") };
            actions = actions.push(action(if muted { BELL_OFF } else { BELL }, Message::Mute, label));
        }
        if temporary {
            let label = t(
                "Temporary channel (gone after a restart): click to keep it",
                "Kanał tymczasowy (znika po restarcie): kliknij, żeby go zachować",
            );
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
            person(
                row![avatar(&buffer.name, 32.0, session.face(&buffer.name)), name].spacing(8).align_y(Center),
                Person::Partner,
                self.over.as_ref(),
            )
        });
        let topic = match (is_channel(key), buffer.topic.as_str()) {
            (false, _) => row![],
            (true, "") => {
                row![text(t("No topic set", "Brak tematu")).font(ITALIC).color(colors().faint).size(12).wrapping(text::Wrapping::None)]
            }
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
        let notes = button(icon(STICKY_NOTE, 20.0, colors().muted)).padding(6).style(flat(None, 8.0));
        let notes = notes.on_press(Message::Notes(crate::notes::Do::Open));
        header = header.push(tooltip(notes, tip_box(t("Notes", "Notatki")), tooltip::Position::Bottom));
        let bookmarks = button(icon(BOOKMARK, 20.0, colors().muted)).padding(6).style(flat(None, 8.0)).on_press(Message::Bookmarks);
        header = header.push(tooltip(bookmarks, tip_box(t("Bookmarks", "Zakładki")), tooltip::Position::Bottom));
        let label = text(t("Release notes", "Zmiany wersji")).size(12).font(SEMIBOLD).color(Color::WHITE).wrapping(text::Wrapping::None);
        // In a narrow window the label would push the last buttons out.
        let label = (self.header_width() >= 700.0).then_some(label);
        let changes = button(row![icon(HISTORY, 14.0, Color::WHITE)].push(label).spacing(6).align_y(Center)).padding([6, 10]);
        let changes = changes.style(filled(color!(0x059669), Color::WHITE)).on_press(Message::Changelog(crate::changelog::Do::Load));
        header = header.push(tooltip(changes, tip_box(t("Release notes", "Zmiany wersji")), tooltip::Position::Bottom));
        if key != SERVER {
            let bell = icon(if is_channel(key) && self.is_muted(key) { BELL_OFF } else { BELL }, 20.0, colors().muted);
            let scope = Scope::Chat(session.server.id.clone(), buffer.name.clone());
            let bell = button(bell).padding(6).style(flat(None, 8.0)).on_press(Message::Alerts(scope));
            header = header.push(tooltip(
                bell,
                tip_box(t("Notifications of this conversation", "Powiadomienia tej rozmowy")),
                tooltip::Position::Bottom,
            ));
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
        let name = self
            .sessions
            .get(self.active)
            .and_then(|session| session.model.buffers.get(&lifted.name))
            .map_or(lifted.name.as_str(), |buffer| title(&buffer.name));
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
            let Some((session, buffer)) = session.and_then(|session| Some((session, session.model.buffers.get(key)?))) else {
                return pane_grid::Content::new(space());
            };
            let width = regions.get(&pane).map_or(size.width, |region| region.width);
            // Each has its own list, so nothing moves when the focus does.
            let has_users = width >= WITH_USERS && !buffer.members.is_empty() && !self.hidden.contains(&Panel::Users);
            let width = if has_users { width - USERS_WIDTH as f32 } else { width };
            let chat = row![self.chat(session, key, buffer, tile.away, is_focused, width)]
                .push(has_users.then(|| self.users(session, buffer, USERS_WIDTH, is_focused)));
            let chat = Element::from(chat).map(move |message| Message::Tile(tiles::Do::In(pane, Box::new(message))));
            let color = if is_focused { colors().title } else { colors().muted };
            let image = if key == SERVER {
                icon(SCROLL, 16.0, colors().muted)
            } else if is_channel(key) {
                icon(HASH, 16.0, colors().muted)
            } else {
                avatar(&buffer.name, 20.0, session.face(&buffer.name))
            };
            let mut name = row![image, text(title(&buffer.name)).size(14).font(SEMIBOLD).color(color).wrapping(text::Wrapping::None)]
                .spacing(8)
                .align_y(Center);
            if self.sessions.len() > 1 && key != SERVER {
                name = name.push(text(session.server.title()).size(12).color(colors().faint).wrapping(text::Wrapping::None));
            }
            let close = button(icon(X, 14.0, colors().muted))
                .padding(5)
                .style(flat(None, 4.0))
                .on_press(Message::Tile(tiles::Do::Close(Some(pane))));
            let close = tooltip(close, tip_box(t("Close tile (Ctrl+W)", "Zamknij kafelek (Ctrl+W)")), tooltip::Position::Bottom);
            let bar =
                pane_grid::TitleBar::new(container(name).height(24).align_y(Center).clip(true)).controls(pane_grid::Controls::new(close));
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
                hovered_region: pane_grid::Highlight {
                    background: INDIGO.scale_alpha(0.25).into(),
                    border: border::width(2).color(INDIGO),
                },
                picked_split: highlight(INDIGO),
                hovered_split: highlight(colors().outline),
            })
            .into()
    }

    /// `away` is the number of the next message at the time the user left the end.
    fn chat<'a>(
        &'a self,
        session: &'a Session,
        key: &'a str,
        buffer: &'a Buffer,
        away: Option<i64>,
        is_focused: bool,
        width: f32,
    ) -> Element<'a, Message> {
        let composer = self.composer_of(session, key, is_focused);
        let mut lines = column![].padding([16, 0]).width(Fill);
        if key == SERVER {
            // `as_log` expects a heading.
            lines = lines.push(space());
        } else {
            lines = lines.push(if buffer.lines.len() >= buffer.limit {
                let label = text(t("Show older messages", "Pokaż starsze wiadomości"))
                    .size(12)
                    .line_height(LINE)
                    .font(SEMIBOLD)
                    .color(colors().link);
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
                let label = text(t("Later messages are left out here", "Tu pominięto późniejsze wiadomości"))
                    .size(12)
                    .font(ITALIC)
                    .color(colors().muted);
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
            let style =
                |theme: &Theme, status| motion::Style { border: border::rounded(16), ..filled(INDIGO, Color::WHITE)(theme, status) };
            let jump = button(label).padding([8, 12]).style(style).on_press(Message::ShowNewest);
            // Not see-through, since the text of the chat is below.
            let jump = container(jump).style(|_| container::background(colors().chat).border(border::rounded(16)));
            above = above.push(container(jump).padding(padding::all(16).right(28)).align_right(Fill).align_bottom(Fill));
        }
        if let Some(popup) = &composer.popup {
            let close = Message::Compose(Compose::Popup(None));
            above = above.push(mouse_area(space().width(Fill).height(Fill)).on_press(close));
            above = above.push(
                container(motion::unfold(composer.popup(popup), true))
                    .padding(padding::horizontal(16))
                    .align_right(Fill)
                    .align_bottom(Fill),
            );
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
        let mut title =
            row![container(caption(format!("{} — {}", t("Users", "Użytkownicy"), buffer.members.len()))).width(Fill)].align_y(Center);
        if session.sender.is_some() {
            let refresh = button(motion::turning(REFRESH, 14.0, colors().muted, buffer.refreshed))
                .padding(4)
                .style(flat(None, 4.0))
                .on_press(Message::RefreshUsers);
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
                let mut header =
                    row![icon(if folded { CHEVRON_RIGHT } else { CHEVRON_DOWN }, 12.0, colors().muted)].spacing(6).align_y(Center);
                if index < USERS_GROUP {
                    header = header.push(icon(image, 14.0, color));
                }
                header = header.push(caption(format!("{} — {}", t(en, pl), nicks.len())));
                list = list.push(
                    button(header)
                        .width(Fill)
                        .padding(padding::all(8).top(12).bottom(4))
                        .style(flat(None, 6.0))
                        .on_press(Message::Fold(index)),
                );
                if folded {
                    continue;
                }
            }
            hidden += nicks.len().saturating_sub(room);
            for nick in nicks.into_iter().take(room) {
                room -= 1;
                // Inside the group of a role the header already tells it.
                let role = buffer
                    .members
                    .get(&nick.to_lowercase())
                    .and_then(|(prefixes, _)| role_of(prefixes))
                    .filter(|_| !is_grouped || index == AWAY_GROUP);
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

    fn user<'a>(
        &'a self,
        session: &'a Session,
        nick: &'a str,
        name: &'a str,
        role: Option<usize>,
        is_focused: bool,
    ) -> Element<'a, Message> {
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
            let dot = container(bar(10, 10, colors().warning, border::radius(5)))
                .padding(2)
                .style(|_| container::background(colors().side).border(border::rounded(7)));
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
        let label =
            if nick.eq_ignore_ascii_case(&model.nick) { t("Message yourself", "Napisz do siebie") } else { t("Message", "Wiadomość") };
        let write =
            row![icon(MESSAGE, 14.0, Color::WHITE), text(label).size(12).font(MEDIUM).color(Color::WHITE)].spacing(6).align_y(Center);
        let write = button(write)
            .height(32)
            .padding([8, 12])
            .style(filled(INDIGO_DARK, Color::WHITE))
            .on_press(Message::Open(self.active, nick.into()));
        let member = model.buffers[&model.active].members.get(&nick.to_lowercase());
        let role = member.and_then(|(prefixes, _)| role_of(prefixes));
        let role = role.map(|role| {
            let (_, _, _, image, color) = ROLES[role];
            row![icon(image, 16.0, color), text(ROLE_NAMES[role].get()).size(12).font(MEDIUM).color(color)].spacing(6).align_y(Center)
        });

        let fact = |label: &'a str, value: String, font, color| {
            let value = text(value)
                .size(11)
                .font(font)
                .color(color)
                .align_x(iced::alignment::Horizontal::Right)
                .wrapping(text::Wrapping::Glyph)
                .width(Fill);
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
                row![container(text(name).size(16).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None))
                    .width(Fill)
                    .clip(true)]
                .push(role)
                .spacing(8)
                .align_y(Center),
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
            Scope::All => (
                t("Notifications", "Powiadomienia").to_string(),
                t("A server or a conversation can have its own settings.", "Serwer albo rozmowa może mieć własne ustawienia."),
            ),
            Scope::Server(id) => {
                let name = self.sessions.iter().find(|session| session.server.id == *id).map_or("", |session| session.server.title());
                (format!("{}: {name}", t("Notifications", "Powiadomienia")), FROM_CLIENT.get())
            }
            Scope::Chat(_, chat) => (
                format!("{}: {chat}", t("Notifications", "Powiadomienia")),
                t("\"Default\" follows the settings of the server.", "„Domyślne” bierze wartość z ustawień serwera."),
            ),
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
            let line = rich_text(spans)
                .on_link_click(Message::Link)
                .size(13)
                .font(Font::MONOSPACE)
                .color(colors().strong)
                .wrapping(text::Wrapping::None);
            container(line).height(18).into()
        });
        let both = Direction::Both {
            vertical: Scrollbar::new().width(8).scroller_width(6),
            horizontal: Scrollbar::new().width(8).scroller_width(6),
        };
        let content = scrollable(container(column(lines)).padding(16))
            .auto_scroll(true)
            .direction(both)
            .style(|_, status| scroll_style(status, None))
            .width(Fill);
        let policy = pick(motd_choices(self.client.motd), &(session.server.motd, false), |(motd, nowhere)| Message::Motd(motd, nowhere));
        let mut content = column![container(content)
            .max_height(420)
            .style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().edge)))]
        .spacing(8);
        if self.client.motd_previews {
            let links = session
                .model
                .motd
                .iter()
                .flat_map(|line| split_links(line))
                .filter(|(is_link, link)| *is_link && previews(link, &self.client));
            let shown: Vec<_> = links.filter_map(|(_, link)| preview(link, &self.media, self.client.fold_images, &self.client)).collect();
            if !shown.is_empty() {
                content = content.push(container(scroll(column(shown))).max_height(360));
            }
        }
        column![
            row![icon(SCROLL, 20.0, INDIGO), text(t("Message of the day", "Wiadomość dnia")).size(18).font(BOLD).color(colors().title)]
                .spacing(8)
                .align_y(Center),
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
        entry(
            t("Server notifications", "Powiadomienia serwera"),
            BELL,
            colors().muted,
            Some(Message::Alerts(Scope::Server(session.server.id.clone())))
        ),
        entry(t("Join channel", "Dołącz do kanału"), PLUS, colors().muted, join),
        entry(t("Channel list", "Lista kanałów"), LIST, colors().muted, session.sender.is_some().then_some(Message::Channel(Do::List))),
        entry(t("Raw IRC traffic", "Surowy ruch IRC"), TERMINAL, colors().muted, Some(Message::RawLog(crate::raw_log::Do::Open))),
        connection,
        entry(t("Remove server", "Usuń serwer"), TRASH, ROSE, Some(Message::Remove)),
    ])
    .padding(4)
    .width(224)
    .style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)))
    .into()
}

/// The start of a conversation.
fn welcome(buffer: &Buffer) -> Element<'_, Message> {
    let name = title(&buffer.name);
    let mut content = column![].spacing(8);
    let (heading, start) = if is_channel(&buffer.name) {
        let circle = container(icon(HASH, 48.0, colors().title))
            .center(75)
            .style(|_| container::background(colors().line).border(border::rounded(38)));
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
    let content = content
        .push(text(heading).size(30).font(BOLD).color(colors().title).wrapping(WRAP))
        .push(text(start).color(colors().muted).line_height(LINE).wrapping(WRAP));
    container(content).padding(padding::horizontal(16).bottom(16)).into()
}

/// Only that of the open conversation can be looked for.
fn divider<'a>(is_focused: bool) -> Element<'a, Message> {
    let label = row![
        bar(6, 6, Color::WHITE, border::radius(3)),
        text(t("NEW MESSAGES", "NOWE WIADOMOŚCI"))
            .size(10)
            .line_height(text::LineHeight::Absolute(14.into()))
            .font(BOLD)
            .color(Color::WHITE)
    ];
    let pill =
        container(label.spacing(6).align_y(Center)).padding([2, 10]).style(|_| container::background(NEW).border(border::rounded(10)));
    container(row![bar(Fill, 1, NEW.scale_alpha(0.7), border::radius(0)), pill].spacing(8).align_y(Center))
        .id(if is_focused { NEW_ID } else { "other new" })
        .padding([12, 16])
        .into()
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
            hash: 0,
            deleted: false,
            reply: None,
        };
        assert!(continues(&line("23:00:00", Some("Al")), &line("23:04:59", Some("al"))));
        assert!(!continues(&line("23:00:00", Some("al")), &line("23:05:00", Some("al"))));
        assert!(!continues(&line("23:00:00", Some("al")), &line("23:00:01", Some("bob"))));
        assert!(!continues(&line("23:00:00", None), &line("23:00:01", None)));
        let client = Client { dates: crate::servers::Dates::European, ..Client::default() };
        assert_eq!((show_time("2026-12-09 16:46:12", &client).as_str(), show_time("?", &client).as_str()), ("09.12.2026 16:46", "?"));
    }
}
