//! Searching a conversation, like `components/chat/search`: the field in the header, its suggestions and the results.

use chrono::{Datelike, Days, Local, Months, NaiveDate};
use iced::widget::column;

use super::*;
use crate::search::{first_day, Do, Hit, Popup, Window, FIELD_ID, FILTERS, RESULTS_ID};

const ABOUT: [Both; FILTERS.len()] = [
    Both("From a user (nick or real name)", "Od użytkownika (nick lub imię)"),
    Both("User mentioned in the message", "Użytkownik wspomniany w wiadomości"),
    Both("Older than a date — pick from the calendar", "Starsze niż data — wybierz z kalendarza"),
    Both("Newer than a date — pick from the calendar", "Nowsze niż data — wybierz z kalendarza"),
    Both("A specific day — pick from the calendar", "Konkretny dzień — wybierz z kalendarza"),
];
/// On their own, unlike in a date.
const MONTHS: [&str; 12] =
    ["Styczeń", "Luty", "Marzec", "Kwiecień", "Maj", "Czerwiec", "Lipiec", "Sierpień", "Wrzesień", "Październik", "Listopad", "Grudzień"];
const WEEKDAYS: [Both; 7] =
    [Both("Mo", "Pn"), Both("Tu", "Wt"), Both("We", "Śr"), Both("Th", "Cz"), Both("Fr", "Pt"), Both("Sa", "So"), Both("Su", "Nd")];

fn act(action: Do) -> Message {
    Message::Search(action)
}

/// The magnifier in the header, or the field it opens.
pub fn field(window: Option<&Window>) -> Element<'_, Message> {
    let Some(window) = window else {
        let open = button(icon(SEARCH, 20.0, colors().muted)).padding(6).style(flat(None, 8.0)).on_press(act(Do::Open));
        return tooltip(open, tip_box(t("Search", "Szukaj")), tooltip::Position::Bottom).into();
    };
    let input = text_input(t("Search", "Szukaj"), &window.text)
        .id(FIELD_ID)
        .size(14)
        .padding(0)
        .on_input(|text| act(Do::Input(text)))
        .on_submit(act(Do::Submit));
    let input =
        input.style(|_, _| text_input::Style { background: Color::TRANSPARENT.into(), border: Border::default(), ..input_style(false) });
    let close = button(icon(X, 14.0, colors().muted)).padding(2).style(flat(None, 4.0)).on_press(act(Do::Close));
    let close = tooltip(close, tip_box(t("Close search (Esc)", "Zamknij wyszukiwanie (Esc)")), tooltip::Position::Bottom);
    let field = container(row![icon(SEARCH, 14.0, colors().muted), input, close].spacing(6).align_y(Center))
        .width(220)
        .padding([0, 8])
        .center_y(32);
    field.style(|_| container::background(colors().input).border(border::rounded(6).width(1).color(colors().line))).into()
}

/// The list under the field. `right` is the distance of the field from the edge of the window.
pub fn popup<'a>(window: &Window, popup: Popup, right: f32) -> Element<'a, Message> {
    let heading = |label: String| container(caption(label)).padding(padding::horizontal(12).top(8).bottom(4));
    let entry = |index: usize, image, label: String, about: String| {
        let label = text(label).font(MEDIUM).color(colors().title).wrapping(text::Wrapping::None);
        let content = row![icon(image, 14.0, colors().muted), label, text(about).size(12).color(colors().muted).width(Fill)]
            .spacing(8)
            .align_y(Center);
        let is_chosen = index == window.chosen;
        button(content).width(Fill).padding([8, 12]).style(flat(is_chosen.then(|| colors().line), 0.0)).on_press(act(Do::Pick(index)))
    };
    let content = match popup {
        Popup::Filters(filters) => {
            let rows = filters.into_iter().enumerate().map(|(index, filter)| {
                entry(index, if filter < 2 { USER } else { CALENDAR }, FILTERS[filter].into(), ABOUT[filter].get().into()).into()
            });
            column![heading(t("Filters", "Filtry").into()), column(rows)]
        }
        Popup::People(_, people) if people.is_empty() => {
            let hint = t("Type it in: the search covers nicks and real names.", "Wpisz ręcznie — wyszukiwanie obejmuje nick i imię.");
            column![heading(t("Users", "Użytkownicy").into()), container(text(hint).size(12).color(colors().muted)).padding([8, 12])]
        }
        Popup::People(_, people) => {
            let rows = people.into_iter().enumerate().map(|(index, (nick, real))| entry(index, USER, nick, real).into());
            column![heading(t("Users", "Użytkownicy").into()), column(rows)]
        }
        Popup::Day(filter) => {
            let hint = if polish() {
                format!("Wybierz datę dla „{filter}” lub wpisz ją")
            } else {
                format!("Pick a date for “{filter}” or type it")
            };
            column![
                container(text(hint).size(12).color(colors().muted)).padding(padding::horizontal(12).top(8).bottom(4)),
                calendar(window.month)
            ]
        }
    };
    let card = container(content.padding(padding::bottom(4)))
        .width(420)
        .style(|_| container::background(colors().menu).border(border::rounded(6).width(1).color(colors().line)));
    let card = container(motion::unfold(opaque(card), false)).align_right(Fill).padding(padding::right(right).top(42));
    // A click elsewhere closes it, but the header stays in reach.
    let around = column![space().height(46), mouse_area(space().width(Fill).height(Fill)).on_press(act(Do::Hide))];
    stack![around, card].into()
}

fn calendar<'a>(month: NaiveDate) -> Element<'a, Message> {
    let today = Local::now().date_naive();
    let arrow = |image, label, to: Option<NaiveDate>| {
        let arrow =
            button(icon(image, 16.0, colors().muted)).padding(4).style(flat(None, 4.0)).on_press_maybe(to.map(|to| act(Do::Month(to))));
        tooltip(arrow, tip_box(label), tooltip::Position::Bottom)
    };
    let name = if polish() { format!("{} {}", MONTHS[month.month0() as usize], month.year()) } else { month.format("%B %Y").to_string() };
    let head = row![
        arrow(CHEVRON_LEFT, t("Previous month", "Poprzedni miesiąc"), month.checked_sub_months(Months::new(1))),
        text(name).size(13).font(SEMIBOLD).color(colors().title).width(Fill).align_x(Center),
        arrow(CHEVRON_RIGHT, t("Next month", "Następny miesiąc"), month.checked_add_months(Months::new(1))),
    ];
    let mut weeks = column![row(WEEKDAYS.iter().map(|day| text(day.get())
        .size(11)
        .font(SEMIBOLD)
        .color(colors().muted)
        .width(Fill)
        .align_x(Center)
        .into()))]
    .spacing(2);
    let start = month.checked_sub_days(Days::new(month.weekday().num_days_from_monday().into())).unwrap_or(month);
    let mut days = start.iter_days().peekable();
    while days.peek().is_some_and(|day| first_day(*day) <= month) {
        weeks = weeks.push(row(days.by_ref().take(7).map(|day| {
            let color = if first_day(day) == month { colors().title } else { colors().faint };
            let label = text(day.day()).size(12).color(color).font(if day == today { BOLD } else { FONT });
            let look = flat(None, 12.0);
            let button = button(container(label).center(Fill)).width(24).height(24).padding(0).on_press(act(Do::Day(day))).style(
                move |theme, status| {
                    let mut style = look(theme, status);
                    if day == today {
                        style.border = style.border.width(1).color(INDIGO);
                    }
                    style
                },
            );
            container(button).center_x(Fill).into()
        })));
    }
    let quick = |label, day: Option<NaiveDate>| {
        button(text(label).size(12).color(colors().link))
            .padding([2, 8])
            .style(flat(None, 4.0))
            .on_press_maybe(day.map(|day| act(Do::Day(day))))
    };
    let quick = row![quick(t("Today", "Dzisiaj"), Some(today)), quick(t("Yesterday", "Wczoraj"), today.pred_opt())].spacing(4);
    column![head.align_y(Center), weeks, bar(Fill, 1, colors().line, border::radius(0)), container(quick).center_x(Fill)]
        .spacing(6)
        .padding(8)
        .into()
}

/// The panel with the results, in place of the list of users.
pub fn results<'a>(window: &'a Window, session: &'a Session) -> Element<'a, Message> {
    let title = match &window.found {
        _ if window.searching => t("Searching…", "Szukam…").into(),
        Some(Err(_)) => t("Search error", "Błąd wyszukiwania").into(),
        Some(Ok(found)) => count(found.count),
        None => t("Search", "Szukaj").into(),
    };
    let (image, label, about) = if window.newest {
        (
            NEWEST,
            t("Newest", "Najnowsze"),
            t("Newest first. Click for the oldest.", "Najnowsze najpierw. Kliknij, aby zmienić na najstarsze."),
        )
    } else {
        (
            OLDEST,
            t("Oldest", "Najstarsze"),
            t("Oldest first. Click for the newest.", "Najstarsze najpierw. Kliknij, aby zmienić na najnowsze."),
        )
    };
    let turn = row![icon(image, 14.0, colors().muted), text(label).size(12).color(colors().body)].spacing(4).align_y(Center);
    let turn =
        tooltip(button(turn).padding([4, 6]).style(flat(None, 4.0)).on_press(act(Do::Turn)), tip_box(about), tooltip::Position::Bottom);
    let close = button(icon(X, 16.0, colors().muted)).padding(6).style(flat(None, 4.0)).on_press(act(Do::Close));
    let title = container(text(title).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None)).width(Fill).clip(true);
    let mut panel = column![
        container(row![title, turn, close].spacing(4).align_y(Center)).padding([0, 12]).center_y(46),
        bar(Fill, 1, colors().edge, border::radius(0))
    ];

    if !window.query.chips.is_empty() {
        let chips = window.query.chips.iter().map(|chip| {
            const LONGEST: usize = 24;
            let mut value: String = chip.value.chars().take(LONGEST).collect();
            if value.len() < chip.value.len() {
                value.push('…');
            }
            let content = row![
                text(chip.filter).size(12).color(colors().muted),
                text(value).size(12).font(MEDIUM).color(colors().title).wrapping(text::Wrapping::None),
                space().width(4),
                icon(X, 10.0, colors().muted),
            ];
            let chip = button(content.align_y(Center))
                .padding([3, 8])
                .style(flat(Some(colors().line), 12.0))
                .on_press(act(Do::Remove(chip.range.clone())));
            tooltip(chip, tip_box(t("Click to remove the filter", "Kliknij, aby usunąć filtr")), tooltip::Position::Bottom).into()
        });
        panel = panel.push(container(row(chips).spacing(6).wrap()).padding([8, 12])).push(bar(Fill, 1, colors().edge, border::radius(0)));
    }

    let note = |label: String, color| {
        container(text(label).size(12).color(color).wrapping(WRAP).align_x(Center)).center_x(Fill).padding([32, 12]).into()
    };
    let body: Element<'a, Message> = match &window.found {
        None if window.searching => space().into(),
        None => {
            let hint = t("Type a phrase or use filters:", "Wpisz frazę lub użyj filtrów:");
            let regex = t("A regular expression goes between slashes, for example", "Wyrażenie regularne wpisz między ukośnikami, np.");
            note(format!("{hint}\nfrom:  mentions:  before:  after:  during:\n\n{regex} /message \\d+:/"), colors().muted)
        }
        Some(Err(error)) => note(format!("{}\n{error}", t("Search failed.", "Wyszukiwanie nie powiodło się.")), ROSE),
        Some(Ok(found)) if found.hits.is_empty() => note(t("No results", "Brak wyników").into(), colors().muted),
        Some(Ok(found)) => {
            let mut list = column![].padding(padding::vertical(8).right(10).left(8));
            let mut day = "";
            for (index, hit) in found.hits.iter().take(window.shown).enumerate() {
                let own_day = hit.time.get(..10).unwrap_or_default();
                if own_day != day {
                    day = own_day;
                    let label = parse(&hit.time).map_or(day.into(), |time| dates::show(&time, "d MMMM yyyy", polish()));
                    let label = container(text(label).size(12).font(SEMIBOLD).color(colors().body)).center_x(Fill).padding(4);
                    list = list
                        .push(container(label.style(|_| container::background(colors().input).border(border::rounded(4)))).padding([6, 4]));
                }
                list = list.push(result(hit, index, window, session));
            }
            let end = if found.hits.len() > window.shown {
                Element::from(sensor(space().width(Fill).height(20)).on_show(|_| act(Do::More)).anticipate(350).key(window.shown))
            } else {
                let count = found.count;
                let label = match (found.hits.len() < count, polish()) {
                    (true, true) => format!("Pokazano {} z {count}. Dodaj filtr, aby zawęzić wyniki.", found.hits.len()),
                    (true, false) => format!("Showing {} of {count}. Add a filter to narrow them down.", found.hits.len()),
                    (false, true) => format!("Koniec wyników ({count})"),
                    (false, false) => format!("End of results ({count})"),
                };
                container(text(label).size(12).color(colors().faint).align_x(Center)).center_x(Fill).padding(12).into()
            };
            scroll(list.push(end)).id(RESULTS_ID).height(Fill).into()
        }
    };
    row![
        bar(1, Fill, colors().edge, border::radius(0)),
        container(panel.push(body)).width(279).height(Fill).style(|_| container::background(colors().side)),
    ]
    .into()
}

fn result<'a>(hit: &'a Hit, index: usize, window: &Window, session: &'a Session) -> Element<'a, Message> {
    let head = row![
        avatar(&hit.nick, 24.0, session.face(&hit.nick)),
        container(text(&hit.nick).font(SEMIBOLD).color(colors().title).wrapping(text::Wrapping::None)).width(Fill).clip(true),
        text(hit.time.get(11..).unwrap_or_default()).size(12).color(colors().muted),
    ];
    let mut spans: Vec<text::Span<'a, (), Font>> = Vec::new();
    let mut at = 0;
    for mark in window.query.marks(&hit.text) {
        spans.push(text::Span::new(&hit.text[at..mark.start]));
        at = mark.end;
        spans.push(text::Span::new(&hit.text[mark]).color(color!(0x18181b)).background(color!(0xeab308)));
    }
    spans.push(text::Span::new(&hit.text[at..]));
    // Three lines are enough to recognize it.
    let said = container(rich_text(spans).size(13).color(colors().body).line_height(text::LineHeight::Absolute(18.into())).wrapping(WRAP))
        .max_height(54)
        .clip(true);
    let content = column![head.spacing(8).align_y(Center), container(said).padding(padding::left(32))].spacing(2).width(Fill);
    button(content).width(Fill).padding([6, 8]).style(flat(None, 6.0)).on_press(act(Do::GoTo(index))).into()
}

fn count(count: usize) -> String {
    let word = match (polish(), count, count % 10, count % 100) {
        (false, 1, ..) => "result",
        (false, ..) => "results",
        (true, 1, ..) => "wynik",
        (true, _, 2..=4, hundred) if !(12..=14).contains(&hundred) => "wyniki",
        _ => "wyników",
    };
    format!("{count} {word}")
}
