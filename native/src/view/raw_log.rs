//! The window with what was sent and received, like `raw-log-modal.tsx`.

use iced::widget::column;

use super::*;
use crate::raw_log::Do;

pub fn view(session: &Session) -> Element<'_, Message> {
    let close = button(icon(X, 16.0, colors().muted)).padding(4).style(flat(None, 4.0)).on_press(Message::Cancel);
    let heading = text(t("Raw IRC traffic", "Surowy ruch IRC")).size(18).font(BOLD).color(colors().title);
    let about = t(
        "The last lines sent (>>) and received (<<) on this server. Passwords are hidden.",
        "Ostatnie linie wysłane (>>) i odebrane (<<) na tym serwerze. Hasła są ukrywane.",
    );
    let heading = column![row![heading.width(Fill), close].align_y(Center), text(about).color(colors().muted).wrapping(WRAP)].spacing(2);

    let lines = session.log.lines();
    let list: Element<'_, Message> = if lines.list.is_empty() {
        let none =
            t("Nothing yet. Lines appear here as the server talks.", "Na razie nic. Linie pojawią się, gdy serwer zacznie odpowiadać.");
        container(text(none).color(GRAY).wrapping(WRAP)).center_x(Fill).padding(24).into()
    } else {
        let rows = lines.list.iter().map(|line| {
            let color = if line.is_sent { color!(0x7dd3fc) } else { color!(0x6ee7b7) };
            let part = |content, color| Label { wrapping: WRAP, ..label(content, 11.0, Font::MONOSPACE, color) };
            row![part(line.time(), GRAY), container(part(line.content(), color)).width(Fill)].spacing(8).into()
        });
        // The space is the heading that such a list begins with.
        let rows = column![space()].extend(rows);
        scrollable(as_rows(container(rows).padding(padding::right(12)), lines.dropped))
            .auto_scroll(true)
            .direction(Direction::Vertical(Scrollbar::new().width(8).scroller_width(6)))
            .style(|_, status| scroll_style(status, None))
            .anchor_bottom()
            .width(Fill)
            .into()
    };
    // Dark in both looks, like a terminal.
    let list = container(list).height(Fill).width(Fill).padding(8);
    let list = list.style(|_| container::background(color!(0x09090b)).border(border::rounded(6).width(1).color(colors().line)));

    let act = |image, label, action| {
        let content = row![icon(image, 14.0, colors().strong), text(label).size(12)].spacing(6).align_y(Center);
        button(content).padding([6, 10]).style(outlined).on_press_maybe((!lines.list.is_empty()).then_some(Message::RawLog(action)))
    };
    let note = t("Answers to PING are not written down here.", "Odpowiedzi na PING nie są tu zapisywane.");
    let foot = row![
        text(note).size(12).color(colors().muted).width(Fill),
        act(COPY, t("Copy", "Kopiuj"), Do::Copy),
        act(TRASH, t("Clear", "Wyczyść"), Do::Clear),
    ];
    container(column![heading, list, foot.spacing(8).align_y(Center)].spacing(16)).padding(24).into()
}

const GRAY: Color = color!(0x71717a);
