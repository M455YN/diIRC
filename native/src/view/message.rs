//! One message of a chat: its text, author, answer and reactions.

use iced::widget::column;

use super::*;

/// What reveals the message of an ignored person.
pub fn hidden_key(line: &Line) -> String {
    format!("{SPOILER}{}-{}", line.time, line.text)
}

/// Whether a message belongs under the header of the one before it.
pub fn continues(previous: &Line, line: &Line) -> bool {
    let same_author = matches!((&previous.nick, &line.nick), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b));
    same_author && matches!((parse(&previous.time), parse(&line.time)), (Some(a), Some(b)) if b - a < TimeDelta::minutes(5))
}

pub fn parse(time: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(time, "%Y-%m-%d %H:%M:%S").ok()
}

/// A time such as `2026-12-29 16:46:12` in the format of the settings.
pub fn show_time(time: &str, client: &Client) -> String {
    parse(time).map_or_else(|| time.to_string(), |date| dates::show(&date, client.dates.pattern(&client.custom_date), polish()))
}

/// A text with its links coloured and clickable.
pub fn link_spans<'a>(text: &'a str) -> impl Iterator<Item = text::Span<'a, String, Font>> {
    split_links(text).into_iter().map(|(is_link, part)| link_span(is_link, part))
}

pub fn link_span(is_link: bool, part: &str) -> text::Span<'_, String, Font> {
    let span = text::Span::new(part);
    if is_link {
        span.color(colors().link).link(part.to_string())
    } else {
        span
    }
}

pub fn chat_text<'a>(spans: Vec<text::Span<'a, String, Font>>, color: Color) -> Element<'a, Message> {
    ChatText { spans, size: 14.0, line_height: LINE, color, selection: INDIGO.scale_alpha(0.6), on_link: Message::Link }.into()
}

/// What decides how messages look.
pub struct Look<'a> {
    pub session: &'a Session,
    pub client: &'a Client,
    pub me: &'a str,
    /// None when the previews are turned off.
    pub media: Option<&'a Media>,
    /// Whether images start folded.
    pub folds: bool,
    pub revealed: &'a HashSet<String>,
    pub can_reply: bool,
    pub can_react: bool,
    /// Those of this conversation.
    pub bookmarks: Vec<&'a Bookmark>,
    pub reactions: Option<&'a reactions::Chat>,
    /// The numbers of the message that was looked for and of the one being answered.
    pub found: Option<i64>,
    pub answered: Option<i64>,
    /// What is under the pointer.
    pub over: Option<&'a Over>,
}

fn short_time(line: &Line) -> &str {
    line.time.get(11..16).unwrap_or_default()
}

/// The time in front of a line of the compact layout.
fn dense_time<'a>(line: &Line) -> Label<'a> {
    Label { wrapping: text::Wrapping::None, ..label(format!("[{}]", short_time(line)), 12.0, Font::MONOSPACE, colors().faint) }
}

/// A line without an author.
pub fn event<'a>(line: &'a Line, shown: &str, look: &Look<'a>) -> Element<'a, Message> {
    let spans = link_spans(shown).map(|span| span.font(ITALIC).to_static()).collect();
    let body = chat_text(spans, colors().faint);
    if look.client.compact {
        return container(row![dense_time(line), body].spacing(8)).padding([1, 12]).into();
    }
    let time = label(short_time(line), 10.0, Font::MONOSPACE, colors().faint);
    container(row![container(time).center_x(40), body].spacing(8).align_y(Center)).padding([4, 19]).into()
}

/// Stands for a message of an ignored person until `link` is clicked.
pub fn ignored<'a>(line: &'a Line, link: String, look: &Look<'a>) -> Element<'a, Message> {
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
pub fn person<'a>(content: impl Into<Element<'a, Message>>, person: Person, over: Option<&Over>) -> Element<'a, Message> {
    let mut content = container(content);
    let place = Over::Person(person.clone());
    if over == Some(&place) {
        content = content.id(PERSON_ID);
    }
    let area = mouse_area(content).on_right_press(Message::PersonMenu(person));
    area.on_enter(Message::Over(place.clone(), true)).on_exit(Message::Over(place, false)).into()
}

pub fn away_text(reason: &str) -> String {
    let away = t("Away", "Nieobecny");
    if reason.is_empty() {
        away.into()
    } else {
        format!("{away}: {reason}")
    }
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
pub fn message<'a>(line: &'a Line, number: i64, name: Option<&'a str>, continued: bool, look: &Look<'a>) -> Element<'a, Message> {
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
    let previews: Vec<_> =
        media.flat_map(|media| writer.links.iter().filter_map(|link| preview(link, media, look.folds, look.client))).collect();
    let has_previews = !previews.is_empty();
    let kinds = look.reactions.map_or(&[][..], |chat| chat.of(nick, line.hash));
    let body = body.extend(previews).push((!kinds.is_empty()).then(|| chips(kinds, number, look)));

    let (content, padding) = if look.client.compact {
        let author = (!line.action)
            .then(|| Label { wrapping: text::Wrapping::None, ..label(format!("<{name}>"), 14.0, SEMIBOLD, nick_color(nick)) });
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
        (
            row![person(avatar(nick, 40.0, look.session.face(nick)), Person::Avatar(number), look.over), column![header.push(time), body]],
            padding::horizontal(19).top(10).bottom(2),
        )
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
    let (forwards, reacts, is_marked) = (look.client.forward, look.can_react, look.bookmarks.iter().any(|mark| mark.is(line)));
    let (shows_time, has_actions) = (continued && !look.client.compact, look.can_reply && !line.deleted);
    on_hover(base, move || {
        let time = shows_time.then(|| {
            let time = label(short_time(line), 10.0, Font::MONOSPACE, colors().faint);
            let time = container(time).center_x(40);
            if has_previews {
                time.padding(padding::top(2))
            } else {
                time.center_y(Fill)
            }
        });
        // Painted above the row, so it has to stay almost transparent.
        let above = container(time).padding(padding::left(19)).width(Fill).height(Fill);
        let above = above.style(|_| container::background(colors().overlay));
        if has_actions {
            stack![above, actions(number, reacts, is_marked, forwards)].into()
        } else {
            above.into()
        }
    })
}

/// The buttons on the message under the pointer.
fn actions<'a>(number: i64, reacts: bool, is_marked: bool, forwards: bool) -> Element<'a, Message> {
    let act = |image, color, about, action| {
        let button = button(icon(image, 14.0, color)).padding(3).style(flat(Some(colors().solid), 4.0)).on_press(action);
        tooltip(button, tip_box(about), tooltip::Position::Left)
    };
    let body = colors().body;
    let react = Message::Feature(features::Do::Reactions(number));
    let react = reacts.then(|| act(SMILE, body, t("Add reaction", "Dodaj reakcję"), react));
    let (image, color, about) = message_menu::bookmark_look(is_marked);
    let mark = act(image, color, about, Message::Bookmark(number));
    let forward = Message::Feature(features::Do::Forward(number));
    let forward = forwards.then(|| act(FORWARD, body, t("Forward to channel", "Przekaż na kanał"), forward));
    let answer = act(REPLY, body, t("Reply", "Odpowiedz"), Message::Compose(Compose::Reply(Some(number))));
    container(row![].push(react).push(mark).push(forward).push(answer).spacing(4)).align_right(Fill).padding([1, 19]).into()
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

/// System lines are kept in English, as in the Tauri client, and translated when shown.
pub fn system_text(text: &str, polish: bool) -> String {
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
