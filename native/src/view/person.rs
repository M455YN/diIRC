//! The menu under the right mouse button on a person, and the window with what the server knows about them.

use chrono::{DateTime, Local};
use iced::widget::column;

use super::*;
use crate::model::{Known, Whois};
use crate::{Act, Menu};

const WIDTH: f32 = 208.0;
pub(super) const ENTRY: f32 = 32.0;
const MARGIN: f32 = 8.0;
const FRAME: f32 = 5.0;

pub(super) fn entry<'a>(image: &'static [u8], color: Color, label: String, message: Option<Message>) -> Element<'a, Message> {
    let is_off = message.is_none();
    let shade = |color: Color| if is_off { color.scale_alpha(0.5) } else { color };
    let label = container(text(label).color(shade(colors().title)).line_height(LINE).wrapping(text::Wrapping::None)).width(Fill).clip(true);
    let content = row![icon(image, 16.0, shade(color)), label].spacing(8).align_y(Center);
    button(content).width(Fill).height(ENTRY).padding([6, 8]).style(flat(None, 4.0)).on_press_maybe(message).into()
}

/// A frame for entries, placed in the window.
pub(super) fn framed<'a>(entries: Element<'a, Message>, width: f32, left: f32, top: f32) -> Element<'a, Message> {
    let frame = container(entries).padding(FRAME).width(width);
    let frame = frame.style(|_| container::background(colors().menu).border(border::rounded(8).width(1).color(colors().line)));
    container(motion::unfold(opaque(frame), false)).padding(padding::left(left).top(top)).into()
}

impl Menu {
    pub fn view<'a>(&'a self, app: &'a App, session: &'a Session) -> Element<'a, Message> {
        let below = mouse_area(space().width(Fill).height(Fill)).on_press(Message::CloseMenu).on_right_press(Message::CloseMenu);
        // The first event after opening tells where the pointer is.
        let Some(at) = self.at else { return opaque(below.on_move(Message::MenuAt)) };
        stack![opaque(below), responsive(move |window| self.entries(app, session, at, window))].into()
    }

    fn entries<'a>(&'a self, app: &'a App, session: &'a Session, at: Point, window: Size) -> Element<'a, Message> {
        let model = &session.model;
        let nick = self.nick.as_str();
        let online = session.sender.is_some();
        let act = |act| online.then(|| Message::Act(nick.into(), act));
        let grey = colors().muted;
        let write = |both: Both| entry(MESSAGE, grey, both.get().into(), Some(Message::Open(app.active, nick.into())));

        let mut entries = Vec::new();
        let mut invite_at = None;
        if nick.eq_ignore_ascii_case(&model.nick) {
            entries.push(write(Both("Message yourself", "Napisz do siebie")));
            entries.push(if model.away(nick).is_some() {
                entry(USER_CHECK, EMERALD, t("Set back", "Ustaw jako obecny").into(), act(Act::Away(false)))
            } else {
                entry(CLOCK, AMBER, t("Set away", "Ustaw jako nieobecny").into(), act(Act::Away(true)))
            });
        } else {
            let is_ignored = app.client.ignored.iter().any(|mask| mask.eq_ignore_ascii_case(nick));
            let ignore =
                if is_ignored { t("Remove from ignored", "Usuń z ignorowanych") } else { t("Add to ignored", "Dodaj do ignorowanych") };
            entries.push(write(Both("Private message", "Prywatna wiadomość")));
            entries.push(entry(INFO, grey, t("Info (WHOIS)", "Informacje (WHOIS)").into(), act(Act::Whois)));
            entries.push(entry(EYE_OFF, grey, ignore.into(), Some(Message::Act(nick.into(), Act::Ignore(!is_ignored)))));
            invite_at = Some(entries.len());
            let invite = entry(USER_PLUS, grey, t("Invite to channel", "Zaproś na kanał").into(), Some(Message::MenuInvites));
            let arrow = container(icon(CHEVRON_RIGHT, 16.0, grey)).align_right(Fill).center_y(Fill).padding([0, 8]);
            entries.push(mouse_area(container(stack![invite, arrow]).height(ENTRY)).on_enter(Message::MenuInvites).into());
        }
        let mut height = entries.len() as f32 * ENTRY + 2.0 * FRAME;
        if is_channel(&model.active) {
            let has = |prefix| model.has_status(&model.active, nick, &[prefix]);
            let mode = |allowed, mode| if allowed { act(Act::Mode(mode)) } else { None };
            let can_op = model.has_status(&model.active, &model.nick, &['~', '&', '@']);
            let can_voice = can_op || model.has_status(&model.active, &model.nick, &['%']);
            entries.push(container(bar(Fill, 1, colors().line, border::radius(0))).padding([4, 0]).into());
            entries.push(if has('@') {
                entry(SHIELD_OFF, AMBER, t("Remove operator (-o)", "Odbierz operatora (-o)").into(), mode(can_op, "-o"))
            } else {
                entry(QUEEN, EMERALD, t("Give operator (+o)", "Nadaj operatora (+o)").into(), mode(can_op, "+o"))
            });
            entries.push(if has('+') {
                entry(MIC_OFF, ROSE, t("Remove voice (-v)", "Odbierz voice (-v)").into(), mode(can_voice, "-v"))
            } else {
                entry(MIC, color!(0x3b82f6), t("Give voice (+v)", "Nadaj voice (+v)").into(), mode(can_voice, "+v"))
            });
            height += 2.0 * ENTRY + 9.0;
        }

        let left = at.x.min(window.width - WIDTH - MARGIN).max(MARGIN);
        let top = at.y.min(window.height - height - MARGIN).max(MARGIN);
        let menu = framed(column(entries).into(), WIDTH, left, top);
        let Some(index) = invite_at.filter(|_| self.invites) else { return stack![menu].into() };

        let channels: Vec<_> = model.invite_channels().map(|name| entry(HASH, grey, name.into(), act(Act::Invite(name.into())))).collect();
        let height = channels.len().max(1) as f32 * ENTRY + 2.0 * FRAME;
        let channels: Element<'a, Message> = if channels.is_empty() {
            container(text(t("No channels available", "Brak dostępnych kanałów")).size(12).color(colors().faint))
                .height(ENTRY)
                .padding([8, 8])
                .into()
        } else {
            container(scroll(column(channels))).max_height(window.height - 2.0 * (MARGIN + FRAME)).into()
        };
        let beside = left + WIDTH - 2.0;
        let left = if beside + WIDTH + MARGIN > window.width { (left - WIDTH + 2.0).max(MARGIN) } else { beside };
        let top = (top + index as f32 * ENTRY).min(window.height - height - MARGIN).max(MARGIN);
        stack![menu, framed(channels, WIDTH, left, top)].into()
    }
}

impl Whois {
    pub fn view<'a>(&'a self, client: &Client) -> Element<'a, Message> {
        let middle = |label| container(text(label).color(colors().muted)).center_x(Fill).padding([24, 0]).into();
        let content: Element<'a, Message> = if !self.done {
            middle(if self.is_late() {
                t("The server did not answer.", "Serwer nie odpowiedział.")
            } else {
                t("Asking the server...", "Pytam serwer...")
            })
        } else if self.facts.is_empty() {
            middle(t("No such user.", "Nie ma takiego użytkownika."))
        } else {
            let facts = self.facts.iter().map(|(known, value)| {
                let value = if value.is_empty() { "-".into() } else { show(*known, value, client) };
                let value = chat_text(vec![text::Span::new(value)], colors().body);
                row![text(label(*known)).color(colors().muted).line_height(LINE).width(128), container(value).width(Fill)]
                    .spacing(12)
                    .into()
            });
            container(scroll(column(facts).spacing(6))).max_height(400).into()
        };
        column![
            text(format!("WHOIS: {}", self.nick)).size(18).font(BOLD).color(colors().title).wrapping(WRAP),
            text(t(
                "What the server knows about this user. Only the server sees the request.",
                "To, co serwer wie o tym użytkowniku. Zapytanie widzi tylko serwer."
            ))
            .size(12)
            .color(colors().muted)
            .wrapping(WRAP),
            content,
            row![space().width(Fill), primary(t("Close", "Zamknij")).on_press(Message::Cancel)],
        ]
        .spacing(12)
        .width(464)
        .into()
    }
}

fn label(known: Known) -> &'static str {
    match known {
        Known::User => t("User@host", "Użytkownik@host"),
        Known::RealName => t("Real name", "Imię i nazwisko"),
        Known::Server => t("Server", "Serwer"),
        Known::Operator => t("Operator", "Operator"),
        Known::Away => t("Away", "Nieobecny"),
        Known::Idle => t("Idle for", "Bezczynny od"),
        Known::SignOn => t("Signed on", "Zalogowany"),
        Known::Channels => t("Channels", "Kanały"),
        Known::Account => t("Account", "Konto"),
        Known::Bot => t("Bot", "Bot"),
        Known::Host => t("Connecting from", "Połączony z"),
        Known::Modes => t("Modes", "Tryby"),
        Known::Secure => t("Connection", "Połączenie"),
    }
}

fn show(known: Known, value: &str, client: &Client) -> String {
    let shown = match (known, value.parse()) {
        (Known::Idle, Ok(seconds)) => Some(duration(seconds)),
        (Known::SignOn, Ok(time)) => {
            let time = i64::try_from(time).ok().and_then(|time| DateTime::from_timestamp(time, 0));
            time.map(|time| dates::show(&time.with_timezone(&Local).naive_local(), client.dates.pattern(&client.custom_date), polish()))
        }
        _ => None,
    };
    shown.unwrap_or_else(|| value.into())
}

fn duration(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86400, seconds % 86400 / 3600, seconds % 3600 / 60);
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h {minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn durations_leave_out_what_is_zero_at_the_start() {
        assert_eq!([59, 60, 3600, 90_061].map(super::duration), ["0m", "1m", "1h 0m", "1d 1h 1m"]);
    }
}
