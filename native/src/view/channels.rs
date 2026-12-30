//! The windows about channels and the menu under the right mouse button on one.

use iced::widget::column;

use super::form::{heading, small};
use super::person::{entry, framed as menu_frame, ENTRY};
use super::*;
use crate::channels::{ChannelMenu, Do, Kind, List, Window, FIELD_ID};
use crate::tiles;

/// shortcut: only the biggest are drawn, as every row costs time; writing in the filter finds the others.
const SHOWN: usize = 200;
const MENU: f32 = 256.0;
const MARGIN: f32 = 8.0;

const FLAGS: [(char, Both, Both); 7] = [
    (
        'i',
        Both("Invite only (+i)", "Tylko na zaproszenie (+i)"),
        Both("Only invited users can join this channel", "Na kanał mogą wejść tylko zaproszeni"),
    ),
    (
        'm',
        Both("Moderated (+m)", "Moderowany (+m)"),
        Both("Only operators and voiced users can speak", "Pisać mogą tylko operatorzy i osoby z voice"),
    ),
    (
        'n',
        Both("No external messages (+n)", "Bez wiadomości z zewnątrz (+n)"),
        Both("Users outside the channel cannot write to it", "Osoby spoza kanału nie mogą na nim pisać"),
    ),
    (
        't',
        Both("Topic protection (+t)", "Ochrona tematu (+t)"),
        Both("Only operators can change the topic", "Temat mogą zmieniać tylko operatorzy"),
    ),
    (
        'p',
        Both("Private channel (+p)", "Kanał prywatny (+p)"),
        Both("Hidden in the channel list. Many servers support only +s.", "Ukryty na liście kanałów. Wiele serwerów obsługuje tylko +s."),
    ),
    (
        's',
        Both("Secret channel (+s)", "Kanał tajny (+s)"),
        Both("Hidden in the channel list and in queries", "Ukryty na liście kanałów i w zapytaniach"),
    ),
    (
        'a',
        Both("Anonymous channel (+a)", "Kanał anonimowy (+a)"),
        Both("Hides the nicknames in messages. Few servers support it.", "Ukrywa nicki w wiadomościach. Obsługuje go niewiele serwerów."),
    ),
];

fn act(action: Do) -> Message {
    Message::Channel(action)
}

fn problem<'a>(text_: &'a str) -> Element<'a, Message> {
    let content = text(text_).size(12).color(ROSE).wrapping(WRAP);
    let style = |_: &Theme| container::background(ROSE.scale_alpha(0.1)).border(border::rounded(8).width(1).color(ROSE.scale_alpha(0.3)));
    container(content).padding(12).width(Fill).style(style).into()
}

fn title_line<'a>(label: impl text::IntoFragment<'a>) -> Element<'a, Message> {
    text(label).size(20).font(BOLD).color(colors().title).wrapping(WRAP).width(Fill).align_x(Center).into()
}

impl Window {
    pub fn view<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let Some(session) = app.sessions.iter().find(|session| session.server.id == self.server) else { return space().into() };
        let online = session.sender.is_some();
        let modes = session.model.buffers.get(&self.channel.to_lowercase()).map(|buffer| &buffer.modes);
        let has = |flag| modes.is_some_and(|modes| modes.contains(&flag));
        let error = self.error.as_deref().map(problem);
        let submit = |label, ready: bool| primary(label).on_press_maybe((ready && online && !self.waiting).then_some(act(Do::Submit)));
        let input = |hint| field(hint, &self.text).id(FIELD_ID).on_input(|text| act(Do::Text(text))).on_submit(act(Do::Submit));
        match &self.kind {
            Kind::List(list) => list.view(online, error),
            Kind::Topic => {
                let is_operator = session.model.has_status(&self.channel, &session.model.nick, &['~', '&', '@', '%']);
                let locked = has('t') && !is_operator;
                let note = if !online {
                    Some(t(
                        "You are not connected to the server. The topic can only be changed while connected.",
                        "Nie jesteś połączony z serwerem. Temat można zmienić tylko podczas połączenia.",
                    ))
                } else {
                    locked.then(|| {
                        t(
                            "Topic is locked (+t): only channel operators can change it.",
                            "Temat jest zablokowany (+t): zmienić go mogą tylko operatorzy kanału.",
                        )
                    })
                };
                let label = format!("{} {}", t("Channel topic for", "Temat kanału"), self.channel);
                column![title_line(t("Edit channel topic", "Edytuj temat kanału"))]
                    .push(note.map(|note| text(note).size(12).color(AMBER).wrapping(WRAP)))
                    .push(error)
                    .push(
                        column![
                            text(label).size(12).font(BOLD).color(colors().body).wrapping(WRAP),
                            input(t("Set a topic for this channel...", "Ustaw temat tego kanału..."))
                        ]
                        .spacing(8),
                    )
                    .push(row![space().width(Fill), cancel(), submit(t("Save topic", "Zapisz temat"), !locked)].spacing(8))
                    .spacing(16)
                    .width(448)
                    .into()
            }
            Kind::Password => {
                let about = format!(
                    "{} {} {}",
                    t("The channel", "Kanał"),
                    self.channel,
                    t("requires a password to join.", "wymaga hasła, żeby na niego wejść.")
                );
                let label = if self.waiting { t("Joining...", "Dołączanie...") } else { t("Join channel", "Dołącz do kanału") };
                column![
                    title_line(t("Password protected channel", "Kanał chroniony hasłem")),
                    text(about).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center)
                ]
                .push(error)
                .push(
                    column![
                        heading(t("Channel password", "Hasło kanału")),
                        input(t("Enter channel password...", "Wpisz hasło kanału...")).secure(true)
                    ]
                    .spacing(8),
                )
                .push(row![space().width(Fill), cancel(), submit(label, !self.text.trim().is_empty())].spacing(8))
                .spacing(16)
                .width(420)
                .into()
            }
            Kind::Refused => {
                let close = row![space().width(Fill), primary(t("Close", "Zamknij")).on_press(Message::Cancel)];
                let about = text(self.channel.as_str()).font(SEMIBOLD).color(colors().body).wrapping(WRAP).width(Fill).align_x(Center);
                column![title_line(t("Cannot join channel", "Nie można dołączyć do kanału")), about]
                    .push(error)
                    .push(close)
                    .spacing(16)
                    .width(420)
                    .into()
            }
            Kind::Settings { changing, invitee, invited } => {
                let has_key = has('k') || session.server.key(&self.channel).is_some();
                let hint =
                    if has_key { t("Enter new password...", "Wpisz nowe hasło...") } else { t("Enter password...", "Wpisz hasło...") };
                let mark = has_key.then(|| text(t("Protected", "Chroniony")).size(12).font(SEMIBOLD).color(EMERALD));
                let password = column![
                    row![
                        icon(LOCK, 16.0, INDIGO),
                        text(t("Channel password (+k)", "Hasło kanału (+k)")).font(SEMIBOLD).color(colors().strong).width(Fill)
                    ]
                    .push(mark)
                    .spacing(8)
                    .align_y(Center),
                    small(t(
                        "Set a password required to join this channel or remove existing protection.",
                        "Ustaw hasło wymagane do dołączenia do tego kanału lub usuń istniejącą ochronę."
                    )),
                    row![input(hint).secure(true), submit(t("Set password", "Ustaw hasło"), !self.text.trim().is_empty())]
                        .spacing(8)
                        .align_y(Center),
                ];
                let remove =
                    secondary(t("Remove password", "Usuń hasło")).on_press_maybe((online && !self.waiting).then_some(act(Do::RemoveKey)));
                let password = password.push(has_key.then(|| row![space().width(Fill), remove]));

                let mut list = column![setting(password.spacing(10)), heading(t("Channel flags", "Flagi kanału"))].spacing(8);
                for (flag, label, about) in &FLAGS {
                    let flag = *flag;
                    // Moves at once; when the server refuses, it goes back.
                    let on = changing.get(&flag).copied().unwrap_or(has(flag));
                    list = list.push(switch(label.get(), about.get(), on, move |on| act(Do::Flag(flag, on))));
                    if flag == 'i' && has(flag) {
                        let nick = field(t("Enter nickname...", "Wpisz nick..."), invitee)
                            .on_input(|text| act(Do::Invitee(text)))
                            .on_submit(act(Do::Invite));
                        let ready = online && !self.waiting && !invitee.trim().is_empty();
                        let send = primary(t("Send invite", "Wyślij zaproszenie")).on_press_maybe(ready.then_some(act(Do::Invite)));
                        let sent = invited.as_ref().map(|nick| {
                            text(format!("{} {nick}", t("Invite sent to", "Wysłano zaproszenie do"))).size(12).color(EMERALD).wrapping(WRAP)
                        });
                        let label = text(t("Invite user to channel", "Zaproś użytkownika na kanał")).font(SEMIBOLD).color(colors().strong);
                        list = list.push(setting(column![label, row![nick, send].spacing(8).align_y(Center)].push(sent).spacing(8)));
                    }
                }
                let about = format!("{} {}", t("Channel flags and password for", "Flagi i hasło kanału"), self.channel);
                column![column![
                    title_line(t("Channel settings (operator)", "Ustawienia kanału (operator)")),
                    text(about).size(12).color(colors().muted).wrapping(WRAP).width(Fill).align_x(Center)
                ]
                .spacing(4),]
                .push(error)
                .push(container(scroll(container(list).padding(padding::right(12)))).max_height(480))
                .push(row![space().width(Fill), primary(t("Close", "Zamknij")).on_press(Message::Cancel)])
                .spacing(16)
                .width(512)
                .into()
            }
        }
    }
}

impl List {
    fn view<'a>(&'a self, online: bool, error: Option<Element<'a, Message>>) -> Element<'a, Message> {
        let count = self.channels.len();
        let about = if self.loading {
            format!("{} {count}", t("Loading channel list…", "Wczytywanie listy kanałów…"))
        } else if !online {
            t("Not connected to the server.", "Brak połączenia z serwerem.").into()
        } else {
            let users: u64 = self.channels.iter().map(|channel| u64::from(channel.users)).sum();
            if polish() {
                format!("Kanałów: {count}, użytkowników łącznie: {users}.")
            } else {
                format!("{count} channels with {users} users in total.")
            }
        };
        let filter =
            field(t("Find channel or topic", "Szukaj kanału lub tematu"), &self.filter).id(FIELD_ID).on_input(|text| act(Do::Filter(text)));
        let min = field(t("Min. users", "Min. użytkowników"), &self.min_users).on_input(|text| act(Do::MinUsers(text))).width(160);
        let refresh = secondary(t("Refresh", "Odśwież")).on_press_maybe((online && !self.loading).then_some(act(Do::Refresh)));

        let cell = |label: &'a str, color| text(label).size(12).color(color).wrapping(text::Wrapping::None);
        let line = |name: Element<'a, Message>, users: Element<'a, Message>, topic: Element<'a, Message>, join: Element<'a, Message>| {
            row![
                container(name).width(170).clip(true),
                container(users).width(90).align_right(90),
                container(topic).width(Fill).clip(true),
                container(join).width(76).align_right(76)
            ]
            .spacing(12)
            .align_y(Center)
        };
        let head = |label| cell(label, colors().body).font(SEMIBOLD).into();
        let head = line(head(t("Channel", "Kanał")), head(t("Users", "Użytkownicy")), head(t("Topic", "Temat")), space().into());
        let mut rows = column![];
        for index in self.visible.iter().take(SHOWN) {
            let channel = &self.channels[*index];
            let users: Element<'a, Message> = text(channel.users).size(12).color(colors().body).into();
            let join = button(text(t("Join", "Dołącz")).size(12).font(MEDIUM).color(colors().link)).padding([4, 8]).style(flat(None, 4.0));
            let join = join.on_press_maybe(online.then(|| act(Do::Join(channel.name.clone()))));
            let name = cell(&channel.name, colors().title).font(SEMIBOLD).into();
            rows = rows.push(bar(Fill, 1, colors().edge, border::radius(0)));
            rows = rows.push(container(line(name, users, cell(&channel.topic, colors().muted).into(), join.into())).padding([4, 12]));
        }
        let hidden = self.visible.len().saturating_sub(SHOWN);
        let note = if hidden > 0 {
            Some(format!(
                "{}: {hidden}. {}",
                t("Not shown", "Nie pokazano"),
                t("Write a part of the name to find them.", "Wpisz część nazwy, żeby je znaleźć.")
            ))
        } else {
            (!self.loading && self.visible.is_empty()).then(|| t("No channels found.", "Brak kanałów.").into())
        };
        rows = rows.push(note.map(|note| container(text(note).size(12).color(colors().muted)).center_x(Fill).padding([16, 12])));
        let table = column![container(head).padding([8, 12]), container(scroll(rows)).max_height(400)];
        let table =
            container(table).style(|_| container::background(colors().card).border(border::rounded(8).width(1).color(colors().edge)));
        let title = text(t("Channel list", "Lista kanałów")).size(20).font(BOLD).color(colors().title);
        column![column![title, text(about).size(12).color(colors().muted)].spacing(4)]
            .push(error)
            .push(row![filter, min, refresh].spacing(8).align_y(Center))
            .push(table)
            .push(row![space().width(Fill), primary(t("Close", "Zamknij")).on_press(Message::Cancel)])
            .spacing(16)
            .width(720)
            .into()
    }
}

impl ChannelMenu {
    pub fn view<'a>(&'a self, session: &'a Session) -> Element<'a, Message> {
        let below = mouse_area(space().width(Fill).height(Fill)).on_press(Message::CloseMenu).on_right_press(Message::CloseMenu);
        // The first event after opening tells where the pointer is.
        let Some(at) = self.at else { return opaque(below.on_move(Message::MenuAt)) };
        let menu = responsive(move |window| {
            let grey = colors().muted;
            let channel = &self.channel;
            let can_change = session.sender.is_some() && session.model.has_status(channel, &session.model.nick, &['~', '&', '@']);
            let scope = Scope::Chat(session.server.id.clone(), channel.clone());
            let is_channel = is_channel(channel);
            let settings = is_channel.then(|| {
                entry(
                    SLIDERS,
                    grey,
                    t("Channel settings (operator)", "Ustawienia kanału (operator)").into(),
                    can_change.then(|| act(Do::Settings(channel.clone()))),
                )
            });
            let leave = if is_channel { t("Leave channel", "Opuść kanał") } else { t("Close PM", "Zamknij PW") };
            let entries = column![entry(
                TILES,
                grey,
                t("Open beside", "Otwórz obok").into(),
                Some(Message::Tile(tiles::Do::Beside(channel.clone())))
            )]
            .push(settings)
            .push(entry(BELL, grey, t("Notifications", "Powiadomienia").into(), Some(Message::Alerts(scope))))
            .push(container(bar(Fill, 1, colors().line, border::radius(0))).padding([4, 0]))
            .push(entry(X, ROSE, leave.into(), Some(Message::Leave(channel.clone()))));
            let height = if is_channel { 4.0 } else { 3.0 } * ENTRY + 19.0;
            let left = at.x.min(window.width - MENU - MARGIN).max(MARGIN);
            let top = at.y.min(window.height - height - MARGIN).max(MARGIN);
            menu_frame(entries.into(), MENU, left, top)
        });
        stack![opaque(below), menu].into()
    }
}
