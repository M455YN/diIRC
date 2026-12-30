//! Shows formatted messages (`crate::markdown`) like the Tauri client does.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use iced::widget::column;

use super::*;
use crate::markdown::{emoji_size, is_emoji, parse, plain, Block, Piece};
use crate::model::split_mentions;

/// Starts the "addresses" of spoilers, which only show or hide them.
pub const SPOILER: &str = "spoiler:";
/// Lines with nothing in them would have no height; copying leaves this out.
const EMPTY: &str = "\u{2009}";
const GAP: &str = "\u{200b}";

type Span = text::Span<'static, String, Font>;

#[derive(Clone, Copy)]
struct Style {
    size: f32,
    height: f32,
    color: Color,
    font: Font,
}

fn normal() -> Style {
    Style { size: 14.0, height: 20.0, color: colors().body, font: FONT }
}

/// Turns one message into elements and collects its links on the way.
pub struct Writer<'a> {
    text: &'a str,
    /// Our nick, to mark it when it is mentioned.
    me: Option<&'a str>,
    client: &'a Client,
    media: Option<&'a Media>,
    revealed: &'a HashSet<String>,
    /// Tells the spoilers of different messages apart.
    key: u64,
    /// Links to be previewed.
    pub links: Vec<&'a str>,
    /// Whether anything is left when images take the place of their links.
    pub has_text: bool,
}

impl<'a> Writer<'a> {
    pub fn new(
        text: &'a str,
        key: impl Hash,
        me: Option<&'a str>,
        client: &'a Client,
        media: Option<&'a Media>,
        revealed: &'a HashSet<String>,
    ) -> Self {
        let mut hasher = DefaultHasher::new();
        (key, text).hash(&mut hasher);
        Self { text, me, client, media, revealed, key: hasher.finish(), links: Vec::new(), has_text: false }
    }

    pub fn message(&mut self) -> Element<'static, Message> {
        if let Some(size) = emoji_size(self.text, self.client.emoji_size) {
            let style = Style { size, height: (size * 1.35).round(), ..normal() };
            return self.blocks(&plain(self.text), style);
        }
        let blocks = if self.client.markdown { parse(self.text) } else { plain(self.text) };
        self.blocks(&blocks, normal())
    }

    /// A text that is always formatted, like the notes of a version.
    pub fn document(&mut self) -> Element<'static, Message> {
        self.blocks(&parse(self.text), normal())
    }

    /// A message sent with /me: without formatting, after the name of the author.
    pub fn action(&mut self, name: &str) -> Element<'static, Message> {
        let start = vec![
            Span::new("* ").font(BOLD).color(colors().link),
            Span::new(name.to_string()).font(SEMIBOLD).color(colors().title),
            Span::new(" "),
        ];
        self.has_text = true;
        let Some(Block::Text(pieces)) = plain(self.text).pop() else { return space().into() };
        self.pieces(&pieces, Style { font: ITALIC, ..normal() }, start)
    }

    fn blocks(&mut self, blocks: &[Block], style: Style) -> Element<'static, Message> {
        let mut out = column![].width(Fill);
        for (index, block) in blocks.iter().enumerate() {
            let is_item = |block: Option<&Block>| matches!(block, Some(Block::Item(..)));
            if index > 0 && !(is_item(Some(block)) && is_item(blocks.get(index - 1))) {
                out = out.push(space().height(6));
            }
            out = out.push(self.block(block, style));
        }
        out.into()
    }

    fn block(&mut self, block: &Block, style: Style) -> Element<'static, Message> {
        match block {
            Block::Text(pieces) => self.pieces(pieces, style, Vec::new()),
            Block::Heading(level, pieces) => {
                let size = [20.0, 18.0, 16.0, 14.0][(level - 1).min(3)];
                let heading = self.pieces(pieces, Style { size, height: size + 8.0, color: colors().title, font: BOLD }, Vec::new());
                if *level == 1 {
                    column![heading, bar(Fill, 1, colors().line, border::radius(0))].spacing(2).into()
                } else {
                    heading
                }
            }
            Block::Quote(blocks) => {
                let font = Font { style: iced::font::Style::Italic, ..style.font };
                let inner = self.blocks(blocks, Style { font, ..style });
                let inner = container(inner).padding(padding::left(16).vertical(2)).width(Fill);
                stack![inner, bar(4, Fill, colors().solid, border::radius(2))].into()
            }
            Block::Item(depth, number, pieces) => {
                let mark = number.as_ref().map_or("•".to_string(), |number| format!("{number}."));
                let mark = text(mark).size(style.size).line_height(LINE).color(colors().muted);
                let indent = 24.0 * (*depth).min(8) as f32;
                row![space().width(indent), container(mark).width(24).align_right(24), self.pieces(pieces, style, Vec::new())]
                    .spacing(6)
                    .into()
            }
            Block::Code(language, code) => {
                self.has_text = true;
                code_block(language, code)
            }
            Block::Rule => {
                self.has_text = true;
                container(bar(Fill, 1, colors().line, border::radius(0))).padding(padding::vertical(6)).into()
            }
        }
    }

    /// One text for every line, as `ChatText` cannot select across the lines of one.
    fn pieces(&mut self, pieces: &[Piece], style: Style, start: Vec<Span>) -> Element<'static, Message> {
        let mut lines = vec![start];
        for piece in pieces {
            for (index, part) in piece.text.split('\n').enumerate() {
                if index > 0 {
                    lines.push(Vec::new());
                }
                let spans = self.piece(piece, part, style);
                lines.last_mut().expect("starts with one").extend(spans);
            }
        }
        let has_text = |spans: &Vec<Span>| spans.iter().any(|span| !span.text.trim().is_empty());
        self.has_text |= lines.iter().any(has_text);
        // An image takes the place of its link.
        if lines.len() > 1 {
            lines.retain(has_text);
        }
        column(lines.into_iter().map(|spans| chat_line(spans, style))).width(Fill).into()
    }

    fn piece(&mut self, piece: &Piece, part: &str, style: Style) -> Vec<Span> {
        let look = piece.look;
        let font = Font {
            weight: if look.bold { Weight::Bold } else { style.font.weight },
            style: if look.italic { iced::font::Style::Italic } else { style.font.style },
            ..if look.code { Font::MONOSPACE } else { FONT }
        };
        let dress = |span: Span| {
            let span = span.font(font).underline(look.underline).strikethrough(look.strike);
            if look.bold {
                span.color(colors().title)
            } else {
                span
            }
        };
        if part.is_empty() {
            return Vec::new();
        }
        let spoiler = look.spoiler.map(|number| format!("{SPOILER}{:x}-{number}", self.key));
        if let Some(spoiler) = &spoiler {
            if !self.revealed.contains(spoiler) {
                // Emoji have colours of their own, which would show.
                let hidden: String = part.chars().map(|c| if is_emoji(c) { 'M' } else { c }).collect();
                let span = dress(Span::new(hidden)).color(colors().solid).background(colors().solid).border(border::rounded(3));
                return vec![span.link(spoiler.clone())];
            }
        }
        if look.code {
            let edge = border::rounded(4).width(1).color(colors().line);
            let span = dress(Span::new(part.to_string()))
                .size(13)
                .color(colors().code_text)
                .background(colors().code)
                .border(edge)
                .padding([1, 4]);
            // The padding is painted over the neighbours, so thin spaces make room for it.
            return vec![Span::new("\u{2009}"), span, Span::new("\u{2009}")];
        }
        if let Some(address) = &piece.link {
            self.found(address);
            return vec![dress(Span::new(part.to_string())).color(colors().link).link(address.clone())];
        }
        let mut spans = Vec::new();
        for (is_link, part) in split_links(part) {
            if is_link {
                self.found(part);
                if self.media.is_none_or(|media| !previews(part, self.client) || !media.replaces(part)) {
                    spans.push(dress(Span::new(part.to_string())).color(colors().link).link(part.to_string()));
                }
                continue;
            }
            let Some(me) = self.me else {
                spans.push(dress(Span::new(part.to_string())));
                continue;
            };
            for (mention, part) in split_mentions(part, me, self.client.marked_words()) {
                let span = dress(Span::new(part.to_string()));
                if mention {
                    let edge = border::rounded(4).width(1).color(AMBER.scale_alpha(0.3));
                    let span = span.font(SEMIBOLD).size(12).color(colors().mention).background(AMBER.scale_alpha(0.35)).border(edge);
                    spans.extend([Span::new("\u{2009}"), span.padding([2, 4]), Span::new("\u{2009}")]);
                } else {
                    spans.push(span);
                }
            }
        }
        // A click hides a shown spoiler again; its links stay links.
        if let Some(spoiler) = spoiler {
            let shown = |span: Span| {
                let span = span.background(colors().solid.scale_alpha(0.4)).border(border::rounded(3));
                if span.link.is_some() {
                    span
                } else {
                    span.link(spoiler.clone())
                }
            };
            spans = spans.into_iter().map(shown).collect();
        }
        spans
    }

    fn found(&mut self, link: &str) {
        // The same address in the message itself, which lives as long as its preview.
        let link = self.text.find(link).map(|at| &self.text[at..at + link.len()]);
        if let Some(link) = link.filter(|link| self.media.is_some() && !self.links.contains(link) && previews(link, self.client)) {
            self.links.push(link);
        }
    }
}

fn chat_line(mut spans: Vec<Span>, style: Style) -> Element<'static, Message> {
    // Every word is drawn with one font, so a change inside of a word needs an invisible gap.
    for index in (1..spans.len()).rev() {
        let (before, after) = (&spans[index - 1], &spans[index]);
        if before.font != after.font && before.text.ends_with(char::is_alphanumeric) && after.text.starts_with(char::is_alphanumeric) {
            spans.insert(index, Span::new(GAP));
        }
    }
    let line_height = text::LineHeight::Absolute(style.height.into());
    ChatText { spans, size: style.size, line_height, color: style.color, selection: INDIGO.scale_alpha(0.6), on_link: Message::Link }.into()
}

// shortcut: one colour for all code; add a highlighter when that is not enough.
fn code_block(language: &str, code: &str) -> Element<'static, Message> {
    let copy = row![icon(COPY, 12.0, colors().muted), text(t("Copy code", "Kopiuj kod")).size(11).color(colors().muted)]
        .spacing(4)
        .align_y(Center);
    let copy = button(copy).padding([3, 6]).style(flat(None, 4.0)).on_press(Message::CopyText(code.to_string()));
    let language = if language.is_empty() { t("CODE", "KOD").to_string() } else { language.to_uppercase() };
    let header = row![text(language).size(10).font(SEMIBOLD).color(colors().muted).width(Fill), copy].align_y(Center);
    let header = container(header).padding([2, 12]).style(|_| container::background(colors().card).border(border::rounded(border::top(8))));
    let style = Style { size: 13.0, color: colors().strong, font: Font::MONOSPACE, ..normal() };
    let lines = code.split('\n').map(|line| {
        let line = if line.is_empty() { EMPTY.to_string() } else { line.replace('\t', "    ") };
        chat_line(vec![Span::new(line).font(Font::MONOSPACE)], style)
    });
    let content = column![header, container(column(lines)).padding([8, 12])];
    container(content)
        .padding(1)
        .style(|_| container::background(colors().code).border(border::rounded(8).width(1).color(colors().edge)))
        .into()
}
