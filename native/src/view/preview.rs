//! What is shown for a link in a chat: an image, a film, a tweet or a website. And an image in full size.

use iced::widget::column;

use super::*;

/// Whether the settings allow to look what is behind this link.
pub fn previews(link: &str, client: &Client) -> bool {
    client.pages || !matches!(media::kind(link), Kind::Unknown | Kind::Tweet(_))
}

/// What is behind a link, below its message. Downloads only when it comes close to the visible part.
pub fn preview<'a>(link: &'a str, media: &'a Media, folds: bool, client: &Client) -> Option<Element<'a, Message>> {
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
            let fold = tooltip(
                fold.on_press_with(move || Message::FoldImage(link.into())),
                tip_box(t("Collapse image", "Zwiń obraz")),
                tooltip::Position::Left,
            );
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
    let name = container(text(file_name(link)).size(12).font(SEMIBOLD).color(colors().strong).wrapping(text::Wrapping::None))
        .max_width(180)
        .clip(true);
    let show = row![text(t("Show", "Pokaż")).size(12).font(MEDIUM).color(colors().link), icon(CHEVRON_DOWN, 14.0, colors().link)]
        .spacing(4)
        .align_y(Center);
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
        layers = layers.push(
            container(space())
                .width(Fill)
                .height(Fill)
                .style(|_| container::background(Color::BLACK.scale_alpha(0.2)).border(border::rounded(8))),
        );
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
    let play =
        container(icon(PLAY_SOLID, 24.0, Color::WHITE)).center(56).style(|_| container::background(INDIGO).border(border::rounded(28)));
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
    let site = row![icon(GLOBE, 14.0, colors().muted), text(&page.site).size(11).font(MEDIUM).color(colors().muted).wrapping(WRAP)]
        .spacing(6)
        .align_y(Center);
    let mut content = column![site].spacing(8);
    if !page.title.is_empty() {
        let title = text(&page.title).font(SEMIBOLD).color(colors().link).line_height(LINE).wrapping(WRAP);
        content = content.push(mouse_area(title).interaction(mouse::Interaction::Pointer).on_press(Message::Link(link.into())));
    }
    if !page.description.is_empty() {
        let line = 19.0;
        let description =
            text(&page.description).size(12).color(colors().body).line_height(text::LineHeight::Absolute(line.into())).wrapping(WRAP);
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
fn attached<'a>(
    image: &str,
    media: &'a Media,
    height: f32,
    dress: impl Fn(Element<'a, Message>) -> Element<'a, Message>,
) -> Option<Element<'a, Message>> {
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
    let opens = |content: Element<'a, Message>| {
        mouse_area(content).interaction(mouse::Interaction::Pointer).on_press(Message::Link(link.into())).into()
    };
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
    let count = |image, color, count| {
        row![icon(image, 14.0, color), text(short_count(count)).size(12).font(MEDIUM).color(colors().muted)].spacing(6).align_y(Center)
    };
    let time = chrono::DateTime::from_timestamp(tweet.time, 0)
        .map(|time| time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string());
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
pub fn short_count(count: u64) -> String {
    let (unit, name) = if count < 1000 {
        return count.to_string();
    } else if count < 1_000_000 {
        (1000, "K")
    } else {
        (1_000_000, "M")
    };
    let tenths = (count + unit / 20) / (unit / 10);
    if tenths % 10 == 0 || tenths >= 1000 {
        format!("{}{name}", tenths / 10)
    } else {
        format!("{}.{}{name}", tenths / 10, tenths % 10)
    }
}

/// Makes an image open in full size.
fn zoomable<'a>(image: impl Into<Element<'a, Message>>, link: &str) -> Element<'a, Message> {
    mouse_area(image).interaction(mouse::Interaction::ZoomIn).on_press(Message::View(link.into())).into()
}

impl Viewer {
    pub fn view(&self) -> Element<'_, Message> {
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
        let backdrop =
            container(content).padding(16).width(Fill).height(Fill).style(|_| container::background(Color::BLACK.scale_alpha(0.9)));
        opaque(mouse_area(backdrop).on_press(Message::Cancel))
    }
}
