//! The interface. Sizes, colours and texts follow the React client (`src/components`, `src/locales`).

use std::sync::LazyLock;
use std::time::Instant;

use chrono::{Datelike, NaiveDateTime, TimeDelta};
use iced::font::{Style, Weight};
use iced::widget::scrollable::{Direction, Rail, Scrollbar, Scroller};
use iced::widget::svg::Handle;
use iced::widget::{
    button, checkbox, column, container, hover, mouse_area, opaque, pick_list, rich_text, row, scrollable, space, stack, svg,
    text, text_input, tooltip,
};
use iced::{border, color, padding, Background, Border, Center, Color, Element, Fill, FillPortion, Font, Length, Settings, Theme};

use crate::chat_text::ChatText;
use crate::link::{self, split_links};
use crate::model::{is_channel, split_mentions, Buffer, Line, SERVER};
use crate::repaint::{as_log, as_one_area};
use crate::{App, Field, Form, Link, Message, Panel, Prompt, Session, INPUT_ID, LINES_ID, MAX_MESSAGE_BYTES, PROMPT_ID};

const RAIL: Color = color!(0x1e1f22);
const SIDE: Color = color!(0x2b2d31);
const CHAT: Color = color!(0x313338);
const MENU: Color = color!(0x111214);
// Tailwind colours the React client uses.
const EDGE: Color = color!(0x262626);
const ROUND: Color = color!(0x404040);
const ZINC_100: Color = color!(0xf4f4f5);
const ZINC_300: Color = color!(0xd4d4d8);
const ZINC_400: Color = color!(0xa1a1aa);
const ZINC_500: Color = color!(0x71717a);
const ZINC_600: Color = color!(0x52525b);
const ZINC_700: Color = color!(0x3f3f46);
const EMERALD_400: Color = color!(0x34d399);
const EMERALD: Color = color!(0x10b981);
const INDIGO_400: Color = color!(0x818cf8);
const INDIGO: Color = color!(0x6366f1);
const ROSE: Color = color!(0xf43f5e);
const AMBER: Color = color!(0xf59e0b);
const AMBER_200: Color = color!(0xfde68a);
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
    CHEVRON_DOWN = "chevron-down";
    CHEVRON_RIGHT = "chevron-right";
    HASH = "hash";
    KEY = "key-square";
    KING = "chess-king";
    KNIGHT = "chess-knight";
    MIC = "mic";
    PANEL = "panel-left";
    PLUS = "plus";
    QUEEN = "chess-queen";
    RADIO = "radio";
    SCROLL = "scroll-text";
    SERVERS = "server";
    SETTINGS = "settings";
    UNPLUG = "unplug";
    USER = "user";
    USERS = "users";
    X = "x";
}

/// Channel roles from the highest: status prefix, title, icon and its colour. The last one has no role.
const ROLES: [(char, &str, &str, &[u8], Color); 6] = [
    ('~', "Owners", "Właściciele", KEY, AMBER),
    ('&', "Admins", "Administratorzy", KING, INDIGO),
    ('@', "Operators", "Operatorzy", QUEEN, EMERALD),
    ('%', "Half-operators", "Pół-operatorzy", KNIGHT, color!(0x14b8a6)),
    ('+', "Voiced", "Voice", MIC, color!(0x3b82f6)),
    (' ', "Users", "Użytkownicy", USER, ZINC_400),
];

static POLISH: LazyLock<bool> = LazyLock::new(|| sys_locale::get_locale().is_some_and(|locale| locale.starts_with("pl")));

/// The text in the language of the system: Polish, or English for any other.
pub fn t(en: &'static str, pl: &'static str) -> &'static str {
    if *POLISH {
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
        iced::theme::Palette { background: CHAT, text: ZINC_300, primary: INDIGO, success: EMERALD, warning: AMBER, danger: ROSE },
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
            let mut body = row![self.chat(session, buffer)];
            if shown(Panel::Users) && !buffer.members.is_empty() {
                body = body.push(self.users(session, buffer));
            }
            content = content.push(column![self.header(session, buffer), bar(Fill, 2, EDGE, border::radius(0)), body]);
        }

        let mut layers = stack![content.width(Fill).height(Fill)];
        if let (true, Some(session)) = (self.menu, session) {
            let left = if shown(Panel::Servers) { 80.0 } else { 8.0 };
            let menu = container(opaque(menu(session))).padding(padding::left(left).top(52));
            layers = layers.push(mouse_area(space().width(Fill).height(Fill)).on_press(Message::Menu)).push(menu);
        }
        if let Some(form) = &self.form {
            layers = layers.push(dialog(form.view(session.is_some()), session.is_some()));
        } else if let Some(prompt) = &self.prompt {
            layers = layers.push(dialog(prompt.view(), true));
        } else if let Some(link) = &self.link {
            layers = layers.push(dialog(link.view(), true));
        }
        layers.into()
    }

    /// The bar with the servers on the left.
    fn rail(&self) -> Element<'_, Message> {
        let round = |image, label, action| tip(round_button(icon(image, 24.0, ZINC_400), false, false).on_press_maybe(action), label);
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
            let host = session.server.host.as_str();
            let initials: String = host.trim_start_matches("irc.").chars().take(2).flat_map(char::to_uppercase).collect();
            let initials = text(initials).size(16).font(SEMIBOLD).color(if online { ZINC_100 } else { ZINC_500 });
            let mark = if selected { 36.0 } else if unread > 0 { 10.0 } else { 0.0 };
            let entry = row![
                bar(4, mark, ZINC_100, border::right(4)),
                space().width(8),
                tip(round_button(initials, selected, unread > 0).on_press(Message::Select(index)), host),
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

        let settings = (!self.sessions.is_empty()).then_some(Message::EditServer);
        let rail = column![
            add,
            bar(40, 2, ZINC_700, border::radius(1)),
            scrollable(servers).direction(Direction::Vertical(Scrollbar::hidden())).height(Fill),
            round(SETTINGS, t("Server settings", "Ustawienia serwera"), settings),
        ]
        .spacing(16)
        .align_x(Center);
        container(rail).padding([12, 0]).center_x(72).height(Fill).style(|_| container::background(RAIL)).into()
    }

    /// Channels and private conversations of the open server.
    fn sidebar<'a>(&'a self, session: &'a Session) -> Element<'a, Message> {
        let title = row![
            container(text(&session.server.host).size(16).font(SEMIBOLD).color(ZINC_100).wrapping(text::Wrapping::None)).width(Fill).clip(true),
            icon(CHEVRON_DOWN, 20.0, ZINC_100),
        ]
        .height(Fill)
        .align_y(Center);
        let header = button(title).width(Fill).height(46).padding([0, 12]).style(flat(None, 0.0)).on_press(Message::Menu);

        let connected = session.sender.is_some();
        let mut channels = Vec::new();
        let mut people = column![].spacing(4);
        let mut count = 0;
        for (key, buffer) in &session.model.buffers {
            let selected = *key == session.model.active;
            if is_channel(key) {
                let place = session.server.channels.iter().position(|channel| channel.eq_ignore_ascii_case(key));
                channels.push((place.unwrap_or(usize::MAX), self.conversation(key, buffer, selected)));
            } else if key != SERVER {
                count += 1;
                people = people.push(self.conversation(key, buffer, selected));
            }
        }
        // In the order they were joined or entered in the settings.
        channels.sort_by_key(|(place, _)| *place);
        let channels = column(channels.into_iter().map(|(_, entry)| entry)).spacing(4);
        let server = &session.model.buffers[SERVER];
        let messages = row![
            icon(SCROLL, 16.0, ZINC_400),
            text(t("Server messages", "Wiadomości serwera"))
                .size(12)
                .font(SEMIBOLD)
                .color(if server.unread > 0 { ZINC_100 } else { ZINC_300 })
        ];
        let background = (session.model.active == SERVER).then_some(ZINC_700);
        let messages = button(messages.spacing(8).align_y(Center))
            .width(Fill)
            .padding([6, 8])
            .style(flat(background, 6.0))
            .on_press_with(move || Message::Open(self.active, SERVER.into()));
        if count == 0 {
            let none = text(t("No active private messages", "Brak aktywnych prywatnych wiadomości"));
            people = people.push(container(none.size(12).font(ITALIC).color(ZINC_500)).padding([12, 8]));
        }

        let top = column![
            space().height(8),
            messages,
            space().height(8),
            bar(Fill, 1, ZINC_700, border::radius(0)),
            space().height(8),
            section(t("Text channels", "Kanały tekstowe").into(), t("Join channel", "Dołącz do kanału"), connected.then_some(Message::Prompt(true))),
            channels,
        ];
        let split = container(bar(40, 3, ZINC_600, border::radius(2))).center_x(Fill).center_y(8);
        let private = format!("{} ({count})", t("Private messages", "Wiadomości prywatne"));
        let bottom = column![
            container(section(private, t("Start private message", "Rozpocznij prywatną wiadomość"), Some(Message::Prompt(false)))).padding([4, 12]),
            scroll(container(people).padding([0, 12])).height(Fill),
        ];
        let mut panel = column![
            header,
            bar(Fill, 2, EDGE, border::radius(0)),
            scroll(container(top).padding([0, 12])).height(FillPortion(1)),
            split,
            bottom.height(FillPortion(1)),
        ];
        let history_errors = self.sessions.iter().filter_map(|session| session.model.history_error.as_ref());
        for error in self.error.iter().chain(history_errors) {
            panel = panel.push(container(text(error).size(12).color(ROSE).wrapping(WRAP)).padding([4, 12]));
        }
        container(panel).width(240).height(Fill).style(|_| container::background(SIDE)).into()
    }

    fn conversation<'a>(&'a self, key: &'a str, buffer: &'a Buffer, selected: bool) -> Element<'a, Message> {
        let channel = is_channel(key);
        let unread = buffer.unread > 0;
        let accent = if buffer.mentioned || !channel { ROSE } else { INDIGO };
        let image = if channel {
            icon(HASH, 20.0, if selected { ZINC_300 } else if unread { INDIGO_400 } else { ZINC_400 })
        } else {
            avatar(&buffer.name, 28.0)
        };
        let name = text(title(&buffer.name))
            .font(if unread { BOLD } else { SEMIBOLD })
            .color(if selected || unread { ZINC_100 } else { ZINC_400 })
            .wrapping(text::Wrapping::None);
        let mut content = row![image, container(name).width(Fill).clip(true)].spacing(8).align_y(Center);
        if unread {
            content = content.push(badge(buffer.unread, buffer.mentioned || !channel));
        }
        let background = if selected { Some(ZINC_700) } else { unread.then(|| if channel { INDIGO } else { ROSE }.scale_alpha(0.15)) };
        let entry = button(content)
            .width(Fill)
            .padding(8)
            .style(flat(background, 6.0))
            .on_press_with(move || Message::Open(self.active, key.into()));
        let mark = container(bar(6, if unread { 16 } else { 0 }, accent, border::right(6))).center_y(Fill);
        let label = if channel { t("Leave", "Opuść") } else { t("Close PM", "Zamknij PW") };
        let leave = tip(
            button(icon(X, 16.0, ZINC_300)).padding(2).style(flat(Some(ZINC_600), 4.0)).on_press_with(move || Message::Leave(key.into())),
            label,
        );
        hover(stack![entry, mark], container(leave).align_right(Fill).center_y(Fill).padding(padding::right(8)))
    }

    fn header<'a>(&'a self, session: &'a Session, buffer: &'a Buffer) -> Element<'a, Message> {
        let key = &session.model.active;
        let toggle = |image, panel, hide, show| {
            let hidden = self.hidden.contains(&panel);
            let color = if hidden { ZINC_400 } else { INDIGO_400 };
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
            icon(SCROLL, 20.0, ZINC_400)
        } else if is_channel(key) {
            icon(HASH, 20.0, ZINC_400)
        } else {
            avatar(&buffer.name, 32.0)
        });
        header = header.push(text(title(&buffer.name)).size(16).font(SEMIBOLD).color(Color::WHITE).wrapping(text::Wrapping::None));
        let topic = match (is_channel(key), buffer.topic.as_str()) {
            (false, _) => row![],
            (true, "") => row![text(t("No topic set", "Brak tematu")).font(ITALIC).color(ZINC_500).size(12)],
            (true, topic) => {
                let spans: Vec<text::Span<'a, String, Font>> = link_spans(topic).collect();
                row![rich_text(spans).on_link_click(Message::Link).color(ZINC_400).size(12).wrapping(text::Wrapping::None)]
            }
        };
        if is_channel(key) {
            header = header.push(space().width(4)).push(bar(1, 16, ZINC_700, border::radius(0))).push(space().width(4));
        }
        header = header.push(container(topic).width(Fill).clip(true)).push(status(session));
        if session.connection.is_none() {
            header = header.push(primary(t("Connect", "Połącz")).padding([5, 12]).on_press(Message::Connect));
        }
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

    fn chat<'a>(&'a self, session: &'a Session, buffer: &'a Buffer) -> Element<'a, Message> {
        let key = &session.model.active;
        let mut lines = column![].padding([16, 0]).width(Fill);
        if key == SERVER {
            // `as_log` expects a heading.
            lines = lines.push(space());
        } else {
            lines = lines.push(if buffer.lines.len() >= buffer.limit {
                let label = text(t("Show older messages", "Pokaż starsze wiadomości")).size(12).line_height(LINE).font(SEMIBOLD).color(INDIGO_400);
                Element::from(container(button(label).style(flat(None, 6.0)).on_press(Message::ShowOlder)).center_x(Fill))
            } else {
                welcome(buffer)
            });
        }
        let new_from = buffer.lines.len().checked_sub(buffer.fresh).filter(|_| buffer.fresh > 0);
        let mut previous: Option<&Line> = None;
        for (index, line) in buffer.lines.iter().enumerate() {
            let is_new = new_from == Some(index);
            if is_new {
                lines = lines.push(divider());
            }
            lines = lines.push(message(line, !is_new && previous.is_some_and(|previous| continues(previous, line)), &session.model.nick));
            previous = Some(line);
        }

        let hint = if session.sender.is_none() {
            t("Disconnected from IRC server", "Rozłączono z serwerem IRC").to_string()
        } else if key == SERVER {
            t("Command, e.g. /join #channel", "Komenda, np. /join #kanał").to_string()
        } else {
            format!("{} {}", t("Message", "Wiadomość do"), buffer.name)
        };
        let input = text_input(&hint, &self.draft)
            .id(INPUT_ID)
            .on_input(Message::Draft)
            .on_submit(Message::Send)
            .padding([12, 12])
            .style(|_, _| text_input::Style { background: Color::TRANSPARENT.into(), border: Border::default(), ..input_style(false) });
        let counter = container(text(format!("{}/{MAX_MESSAGE_BYTES}", self.draft.len())).size(10).font(Font::MONOSPACE).color(ZINC_400))
            .padding([2, 6])
            .style(|_| container::background(color!(0x27272a, 0.8)).border(border::rounded(4)));
        let input = container(row![input, counter, space().width(12)].align_y(Center))
            .style(|_| container::background(ZINC_700.scale_alpha(0.75)).border(border::rounded(8)));
        column![
            scrollable(as_log(lines, buffer.first))
                .id(LINES_ID)
                .direction(Direction::Vertical(Scrollbar::new().width(12).scroller_width(8).spacing(0)))
                .style(|_, status| scroll_style(status, Some(SIDE)))
                .anchor_bottom()
                .height(Fill)
                .width(Fill),
            container(input).padding(padding::all(16).bottom(24)),
        ]
        .width(Fill)
        .into()
    }

    fn users<'a>(&'a self, session: &'a Session, buffer: &'a Buffer) -> Element<'a, Message> {
        // The map sorts by nick, so every group is sorted too.
        let mut groups: [Vec<&str>; ROLES.len()] = Default::default();
        for (prefixes, nick) in buffer.members.values() {
            let role = ROLES.iter().position(|role| prefixes.starts_with(role.0)).unwrap_or(ROLES.len() - 1);
            groups[role].push(nick);
        }
        let mut list = column![container(caption(format!("{} — {}", t("Users", "Użytkownicy"), buffer.members.len()))).padding(padding::all(8).top(0))];
        let has_roles = groups[..ROLES.len() - 1].iter().any(|group| !group.is_empty());
        // shortcut: the whole list is laid out, so it is cut; virtualize it to show everyone.
        let mut room = VISIBLE_MEMBERS;
        let mut hidden = 0;
        for (index, ((_, en, pl, image, color), nicks)) in ROLES.into_iter().zip(groups).enumerate() {
            let folded = self.folded.contains(&index);
            if has_roles && !nicks.is_empty() {
                let mut header = row![icon(if folded { CHEVRON_RIGHT } else { CHEVRON_DOWN }, 12.0, ZINC_400)].spacing(6).align_y(Center);
                if index < ROLES.len() - 1 {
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
                list = list.push(self.user(session, nick));
            }
        }
        if hidden > 0 {
            let more = if *POLISH { format!("i jeszcze {hidden}") } else { format!("and {hidden} more") };
            list = list.push(container(text(more).size(12).color(ZINC_400)).padding(8));
        }
        let panel = scroll(container(list.width(Fill)).padding(padding::horizontal(8).vertical(16))).height(Fill);
        row![
            bar(1, Fill, EDGE, border::radius(0)),
            container(panel).width(239).height(Fill).style(|_| container::background(SIDE)),
        ]
        .into()
    }

    fn user<'a>(&'a self, session: &'a Session, nick: &'a str) -> Element<'a, Message> {
        let name = column![
            text(nick).font(MEDIUM).color(ZINC_300).line_height(LINE).wrapping(text::Wrapping::None),
            text("Online").size(11).color(EMERALD_400).line_height(text::LineHeight::Absolute(14.into())),
        ];
        let is_me = nick.eq_ignore_ascii_case(&session.model.nick);
        button(row![avatar(nick, 32.0), container(name).width(Fill).clip(true)].spacing(8).align_y(Center))
            .width(Fill)
            .padding([4, 8])
            .style(flat(None, 6.0))
            .on_press_maybe((!is_me).then(|| Message::Open(self.active, nick.into())))
            .into()
    }
}

/// The name without the `#`, which is drawn as an icon.
fn title(name: &str) -> &str {
    name.strip_prefix('#').unwrap_or(name)
}

/// The dot saying whether the server is connected, with details when it is not.
fn status(session: &Session) -> Element<'_, Message> {
    let (color, label) = match (&session.connection, &session.sender, &session.closed) {
        (Some(_), Some(_), _) => (EMERALD, None),
        (Some(_), None, _) if !session.server.connect => (AMBER, Some(t("Disconnecting…", "Rozłączanie…").to_string())),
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
        content = content.push(text(label).size(12).font(MEDIUM).color(ZINC_300));
    }
    let pill = container(content)
        .padding([6, 12])
        .style(|_| container::background(RAIL).border(border::rounded(20).width(1).color(ZINC_700)));
    tooltip(pill, tip_box(tooltip_label), tooltip::Position::Bottom).into()
}

fn menu(session: &Session) -> Element<'_, Message> {
    let entry = |label, image, color, action| {
        button(row![text(label).font(MEDIUM).color(color).width(Fill), icon(image, 16.0, color)].align_y(Center))
            .width(Fill)
            .padding([8, 12])
            .style(flat(None, 4.0))
            .on_press_maybe(action)
    };
    let connection = if session.connection.is_some() || session.retry.is_some() {
        entry(t("Disconnect from server", "Rozłącz z serwerem"), UNPLUG, color!(0xfbbf24), Some(Message::Disconnect))
    } else {
        entry(t("Connect to server", "Połącz z serwerem"), RADIO, EMERALD_400, Some(Message::Connect))
    };
    let join = session.sender.is_some().then_some(Message::Prompt(true));
    container(column![
        entry(t("Server settings", "Ustawienia serwera"), SETTINGS, ZINC_400, Some(Message::EditServer)),
        entry(t("Join channel", "Dołącz do kanału"), PLUS, ZINC_400, join),
        connection,
    ])
    .padding(4)
    .width(224)
    .style(|_| container::background(MENU).border(border::rounded(6).width(1).color(EDGE)))
    .into()
}

/// Shows a window above the app. A click outside closes it when it can be closed.
fn dialog(content: Element<'_, Message>, can_close: bool) -> Element<'_, Message> {
    let card = container(content)
        .padding(24)
        .style(|_| container::background(CHAT).border(border::rounded(12).width(1).color(ZINC_700)));
    let mut backdrop = mouse_area(
        container(scrollable(opaque(card)).direction(Direction::Vertical(Scrollbar::hidden())))
            .center(Fill)
            .padding(16)
            .style(|_| container::background(Color::BLACK.scale_alpha(0.8))),
    );
    if can_close {
        backdrop = backdrop.on_press(Message::Cancel);
    }
    opaque(backdrop)
}

impl Link {
    fn view(&self) -> Element<'_, Message> {
        let host = link::host(&self.url);
        let address = container(text(&self.url).size(12).font(Font::MONOSPACE).color(ZINC_100).wrapping(WRAP).width(Fill))
            .padding(8)
            .style(|_| container::background(RAIL).border(border::rounded(6)));
        let mut content = column![
            text(t("Open this link?", "Otworzyć ten link?")).size(20).font(BOLD).color(ZINC_100),
            text(t(
                "The link opens outside Luna. Check the address before you continue.",
                "Link otworzy się poza Luną. Sprawdź adres, zanim przejdziesz dalej.",
            ))
            .color(ZINC_400),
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
            text(heading).size(20).font(BOLD).color(ZINC_100).width(Fill).align_x(Center),
            input,
            row![space().width(Fill), cancel(), primary(action).on_press(Message::PromptSubmit)].spacing(8),
        ]
        .spacing(16)
        .width(360)
        .into()
    }
}

impl Form {
    fn view(&self, can_cancel: bool) -> Element<'_, Message> {
        let input = |label: String, hint, value, name| {
            let input = field(hint, value).on_input(move |value| Message::Input(name, value)).on_submit(Message::Save);
            column![text(label.to_uppercase()).size(12).font(BOLD).color(ZINC_300), input.secure(matches!(name, Field::Password))].spacing(8)
        };
        let heading = if self.id.is_some() { t("Server settings", "Ustawienia serwera") } else { t("Add a server", "Dodaj serwer") };
        let mut form = column![
            text(heading).size(24).font(BOLD).color(ZINC_100).width(Fill).align_x(Center),
            row![
                input(t("Host / address", "Host / adres").into(), "irc.libera.chat", &self.host, Field::Host).width(FillPortion(2)),
                input("Port".into(), "6697", &self.port, Field::Port).width(FillPortion(1)),
            ]
            .spacing(12),
            checkbox(self.tls).label(t("Use TLS / SSL", "Użyj TLS / SSL")).on_toggle(Message::Tls),
            input("Nick".into(), "Nick", &self.nick, Field::Nick),
            column![
                input(t("Password (optional)", "Hasło (opcjonalnie)").into(), "", &self.password, Field::Password),
                text(t("The password is saved unencrypted on this computer", "Hasło jest zapisywane na tym komputerze bez szyfrowania"))
                    .size(12)
                    .color(ZINC_400),
            ]
            .spacing(6),
            input(t("Channels", "Kanały").into(), "#luna, #test", &self.channels, Field::Channels),
        ]
        .spacing(16)
        .width(440);
        if !self.folders.is_empty() {
            let pick = pick_list(self.folders.as_slice(), self.folder.as_ref(), |folder| Message::Folder(Some(folder)))
                .placeholder(t("Older history from Luna (optional)", "Starsza historia z Luny (opcjonalnie)"))
                .padding(10)
                .width(Fill);
            let clear = secondary(t("Clear", "Wyczyść")).on_press_maybe(self.folder.as_ref().map(|_| Message::Folder(None)));
            form = form.push(row![pick, clear].spacing(8).align_y(Center));
        }
        if let Some(error) = self.error {
            form = form.push(text(error).color(ROSE));
        }
        let mut actions = row![].spacing(8);
        if self.id.is_some() {
            let label = if self.confirm_removal { t("Click again to remove", "Kliknij ponownie, aby usunąć") } else { t("Remove server", "Usuń serwer") };
            actions = actions.push(button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(color!(0xbe123c), Color::WHITE)).on_press(Message::Remove));
        }
        actions = actions.push(space().width(Fill));
        if can_cancel {
            actions = actions.push(cancel());
        }
        form.push(actions.push(primary(t("Save and connect", "Zapisz i połącz")).on_press(Message::Save))).into()
    }
}

/// Whether a message belongs under the header of the one before it.
fn continues(previous: &Line, line: &Line) -> bool {
    let same_author = matches!((&previous.nick, &line.nick), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
    same_author && matches!((parse(&previous.time), parse(&line.time)), (Some(a), Some(b)) if b - a < TimeDelta::minutes(5))
}

fn parse(time: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok()
}

/// `2026-12-29 16:46:12` as `29 Dec 2026, 16:46`.
fn long_time(time: &str, polish: bool) -> String {
    const EN: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    const PL: [&str; 12] = ["sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru"];
    match parse(time) {
        Some(date) => {
            let month = if polish { PL } else { EN }[date.month0() as usize];
            format!("{} {month} {}, {}", date.day(), date.year(), date.format("%H:%M"))
        }
        None => time.to_string(),
    }
}

/// A text with its links coloured and clickable.
fn link_spans<'a>(text: &'a str) -> impl Iterator<Item = text::Span<'a, String, Font>> {
    split_links(text).into_iter().map(|(is_link, part)| link_span(is_link, part))
}

fn link_span(is_link: bool, part: &str) -> text::Span<'_, String, Font> {
    let span = text::Span::new(part);
    if is_link { span.color(INDIGO_400).link(part.to_string()) } else { span }
}

fn chat_text<'a>(spans: Vec<text::Span<'a, String, Font>>, color: Color) -> Element<'a, Message> {
    ChatText { spans, size: 14.0, line_height: LINE, color, selection: INDIGO.scale_alpha(0.6), on_link: Message::Link }.into()
}

fn message<'a>(line: &'a Line, compact: bool, me: &str) -> Element<'a, Message> {
    let short_time = text(line.time.get(11..16).unwrap_or_default()).size(10).font(Font::MONOSPACE).color(ZINC_500).line_height(LINE);
    let Some(nick) = &line.nick else {
        let shown = system_text(&line.text, *POLISH);
        let spans = link_spans(&shown).map(|span| span.font(ITALIC).to_static()).collect();
        let body = chat_text(spans, ZINC_500);
        return container(row![container(short_time).center_x(40), body].spacing(8).align_y(Center)).padding([4, 19]).into();
    };

    let mut spans: Vec<text::Span<'a, String, Font>> = Vec::new();
    if line.action {
        spans.push(text::Span::new("* ").font(BOLD).color(INDIGO_400));
        spans.push(text::Span::new(nick.as_str()).font(SEMIBOLD).color(ZINC_100));
        spans.push(text::Span::new(" "));
    }
    for (is_link, part) in split_links(&line.text) {
        if !line.mention || is_link {
            let span = link_span(is_link, part);
            spans.push(if line.action { span.font(ITALIC) } else { span });
            continue;
        }
        for (mention, part) in split_mentions(part, me) {
            let span = text::Span::new(part);
            if mention {
                let edge = border::rounded(4).width(1).color(AMBER.scale_alpha(0.3));
                let span = span.font(SEMIBOLD).size(12).color(AMBER_200).background(AMBER.scale_alpha(0.35)).border(edge);
                // The padding is painted over the neighbours, so thin spaces make room for it.
                spans.extend([text::Span::new("\u{2009}"), span.padding([2, 4]), text::Span::new("\u{2009}")]);
            } else {
                spans.push(span);
            }
        }
    }
    let body = chat_text(spans, ZINC_300);

    let (content, padding) = if compact {
        (row![space().width(40), body], padding::horizontal(19).vertical(2))
    } else {
        let time = text(long_time(&line.time, *POLISH)).size(12).color(ZINC_400).line_height(LINE);
        let mut header = row![].spacing(8).align_y(Center);
        if !line.action {
            header = header.push(text(nick).font(SEMIBOLD).color(ZINC_100).line_height(LINE));
        }
        (row![avatar(nick, 40.0), column![header.push(time), body]], padding::horizontal(19).top(10).bottom(2))
    };
    let mention = line.mention;
    let base = container(content.spacing(8))
        .padding(padding)
        .width(Fill)
        .style(move |_| if mention { container::background(AMBER.scale_alpha(0.15)) } else { container::Style::default() });
    let mut base = stack![base];
    if mention {
        base = base.push(bar(3, Fill, AMBER, border::radius(0)));
    }
    let time = compact.then(|| container(short_time).center_x(40).center_y(Fill));
    // Painted above the row, so it has to stay almost transparent.
    hover(
        base,
        container(time).padding(padding::left(19)).width(Fill).height(Fill).style(|_| container::background(Color::WHITE.scale_alpha(0.03))),
    )
}

/// The start of a conversation.
fn welcome(buffer: &Buffer) -> Element<'_, Message> {
    let name = title(&buffer.name);
    let mut content = column![].spacing(8);
    let (heading, start) = if is_channel(&buffer.name) {
        let circle = container(icon(HASH, 48.0, Color::WHITE)).center(75).style(|_| container::background(ZINC_700).border(border::rounded(38)));
        content = content.push(circle);
        if *POLISH {
            (format!("Witaj na #{name}"), format!("To początek kanału #{name}."))
        } else {
            (format!("Welcome to #{name}"), format!("This is the beginning of the #{name} channel."))
        }
    } else if *POLISH {
        (name.to_string(), format!("To początek Twojej rozmowy z {name}."))
    } else {
        (name.to_string(), format!("This is the beginning of your conversation with {name}."))
    };
    let content = content.push(text(heading).size(30).font(BOLD).color(ZINC_100).wrapping(WRAP)).push(text(start).color(ZINC_400).line_height(LINE).wrapping(WRAP));
    container(content).padding(padding::horizontal(16).bottom(16)).into()
}

fn divider<'a>() -> Element<'a, Message> {
    let label = row![bar(6, 6, Color::WHITE, border::radius(3)), text(t("NEW MESSAGES", "NOWE WIADOMOŚCI")).size(10).line_height(text::LineHeight::Absolute(14.into())).font(BOLD).color(Color::WHITE)];
    let pill = container(label.spacing(6).align_y(Center)).padding([2, 10]).style(|_| container::background(NEW).border(border::rounded(10)));
    container(row![bar(Fill, 1, NEW.scale_alpha(0.7), border::radius(0)), pill].spacing(8).align_y(Center)).padding([12, 16]).into()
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

fn avatar<'a>(name: &str, size: f32) -> Element<'a, Message> {
    let color = avatar_color(name);
    container(icon(USER, size / 2.0, Color::WHITE))
        .center(size)
        .style(move |_| container::background(color).border(border::rounded(size / 2.0)))
        .into()
}

/// `hsl(hue, 60%, 46%)`.
fn avatar_color(name: &str) -> Color {
    let turn = avatar_hue(name) as f32 / 30.0;
    let channel = |n: f32| {
        let k = (n + turn) % 12.0;
        0.46 - 0.276 * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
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
    text(label.to_uppercase()).size(12).font(SEMIBOLD).color(ZINC_400).wrapping(text::Wrapping::None).into()
}

/// The heading of a list with a button that adds to it.
fn section<'a>(label: String, action_label: &'static str, action: Option<Message>) -> Element<'a, Message> {
    let add = tip(button(icon(PLUS, 16.0, ZINC_400)).padding(2).style(flat(None, 4.0)).on_press_maybe(action), action_label);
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

fn tip_box(label: &str) -> Element<'_, Message> {
    container(text(label).size(12).font(SEMIBOLD).color(ZINC_100))
        .padding([6, 12])
        .style(|_| container::background(MENU).border(border::rounded(6).width(1).color(ZINC_700)))
        .into()
}

fn round_button<'a>(content: impl Into<Element<'a, Message>>, selected: bool, ring: bool) -> button::Button<'a, Message> {
    button(container(content).center(Fill)).width(48).height(48).padding(0).style(move |_, status| {
        let active = selected || matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(if active { ZINC_600 } else { ROUND }.into()),
            border: border::rounded(if active { 16 } else { 24 }).width(if ring { 2 } else { 0 }).color(INDIGO),
            ..button::Style::default()
        }
    })
}

/// A button without a frame that lights up under the pointer.
fn flat(background: Option<Color>, radius: f32) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: background.or(hovered.then(|| ZINC_700.scale_alpha(0.5))).map(Background::from),
            border: border::rounded(radius),
            ..button::Style::default()
        }
    }
}

fn filled(color: Color, label: Color) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let faded = !matches!(status, button::Status::Active);
        button::Style {
            background: Some(if faded { color.scale_alpha(0.8) } else { color }.into()),
            text_color: label,
            border: border::rounded(6),
            ..button::Style::default()
        }
    }
}

fn primary(label: &str) -> button::Button<'_, Message> {
    button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(INDIGO, Color::WHITE))
}

fn secondary(label: &str) -> button::Button<'_, Message> {
    button(text(label).font(MEDIUM)).padding([9, 16]).style(filled(ZINC_700, ZINC_100))
}

fn cancel<'a>() -> button::Button<'a, Message> {
    secondary(t("Cancel", "Anuluj")).on_press(Message::Cancel)
}

fn field<'a>(hint: &str, value: &str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).padding(10).style(|_, status| input_style(matches!(status, text_input::Status::Focused { .. })))
}

fn input_style(focused: bool) -> text_input::Style {
    text_input::Style {
        background: RAIL.into(),
        border: border::rounded(6).width(if focused { 2 } else { 1 }).color(if focused { INDIGO } else { ZINC_700 }),
        icon: ZINC_400,
        placeholder: ZINC_400,
        value: ZINC_100,
        selection: INDIGO.scale_alpha(0.6),
    }
}

fn scroll<'a>(content: impl Into<Element<'a, Message>>) -> scrollable::Scrollable<'a, Message> {
    scrollable(as_one_area(content))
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
        scroller: Scroller { background: if held { MENU } else { color!(0x1a1b1e) }.into(), border: border::rounded(6) },
    };
    scrollable::Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: scrollable::default(&Theme::Dark, status).auto_scroll,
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
    fn messages_group_by_author_within_five_minutes() {
        let line = |time: &str, nick: Option<&str>| Line {
            time: format!("2026-12-29 {time}"),
            nick: nick.map(Into::into),
            text: String::new(),
            action: false,
            mention: false,
        };
        assert!(continues(&line("23:00:00", Some("Al")), &line("23:04:59", Some("al"))));
        assert!(!continues(&line("23:00:00", Some("al")), &line("23:05:00", Some("al"))));
        assert!(!continues(&line("23:00:00", Some("al")), &line("23:00:01", Some("bob"))));
        assert!(!continues(&line("23:00:00", None), &line("23:00:01", None)));
        assert_eq!(long_time("2026-12-09 16:46:12", true), "9 gru 2026, 16:46");
    }
}
