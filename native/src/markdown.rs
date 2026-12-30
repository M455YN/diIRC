//! Formatting of messages. They travel as plain text with the marks of the Tauri client: `**bold**`, `||spoiler||`,
//! "# " and so on. Here are the reading of such texts and the editing done by the buttons of the message field.

use std::ops::Range;

use crate::link::link_at;

/// Stands for a new line inside of one IRC message.
pub const NEWLINE: char = '\u{85}';

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub code: bool,
    /// The number of the spoiler in the message.
    pub spoiler: Option<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Piece {
    pub text: String,
    pub look: Look,
    /// Set for `[text](address)`; addresses in plain sight stay in the text.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// May have more than one line, like every list of pieces.
    Text(Vec<Piece>),
    Heading(usize, Vec<Piece>),
    Quote(Vec<Block>),
    /// How deep it is in the list, its number and the text.
    Item(usize, Option<String>, Vec<Piece>),
    /// The language and the code.
    Code(String, String),
    Rule,
}

pub fn plain(text: &str) -> Vec<Block> {
    vec![Block::Text(vec![Piece { text: text.to_string(), look: Look::default(), link: None }])]
}

/// Whether the text has any formatting.
pub fn is_formatted(text: &str) -> bool {
    parse(text) != plain(text)
}

pub fn parse(text: &str) -> Vec<Block> {
    let marked = text.contains(['*', '_', '~', '|', '`', '\n']) || text.contains("](");
    if !marked && !text.trim_start().starts_with(['#', '>', '-', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']) {
        return plain(text);
    }
    blocks(&text.split('\n').collect::<Vec<_>>(), &mut 0)
}

fn blocks(lines: &[&str], spoilers: &mut usize) -> Vec<Block> {
    let mut out = Vec::new();
    let mut paragraph: Vec<&str> = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at];
        let (block, used) = match special(&lines[at..], spoilers) {
            Some((block, used)) => (Some(block), used),
            // An empty line ends a paragraph.
            None if line.trim().is_empty() => (None, 1),
            None => {
                paragraph.push(line);
                at += 1;
                continue;
            }
        };
        flush(&mut paragraph, &mut out, spoilers);
        out.extend(block);
        at += used;
    }
    flush(&mut paragraph, &mut out, spoilers);
    out
}

fn flush(paragraph: &mut Vec<&str>, out: &mut Vec<Block>, spoilers: &mut usize) {
    if !paragraph.is_empty() {
        out.push(Block::Text(inline(&paragraph.join("\n"), spoilers)));
        paragraph.clear();
    }
}

/// A block that is not a paragraph, and how many lines it takes.
fn special(lines: &[&str], spoilers: &mut usize) -> Option<(Block, usize)> {
    let line = lines[0];
    let trimmed = line.trim();
    if let Some(language) = trimmed.strip_prefix("```").filter(|rest| !rest.contains('`')) {
        let end = lines[1..].iter().position(|line| line.trim() == "```")?;
        return Some((Block::Code(language.trim().to_string(), lines[1..=end].join("\n")), end + 2));
    }
    if ["---", "___", "***"].contains(&trimmed) {
        return Some((Block::Rule, 1));
    }
    if let Some((level, text)) = heading(line) {
        return Some((Block::Heading(level, inline(text, spoilers)), 1));
    }
    let quoted: Vec<&str> = lines.iter().map_while(|line| line.strip_prefix("> ").or((*line == ">").then_some(""))).collect();
    if !quoted.is_empty() {
        return Some((Block::Quote(blocks(&quoted, spoilers)), quoted.len()));
    }
    let text = line.trim_start();
    let depth = (line.len() - text.len()) / 2;
    if let Some(text) = text.strip_prefix("- ").or(text.strip_prefix("* ")) {
        return Some((Block::Item(depth, None, inline(text, spoilers)), 1));
    }
    let digits = number(text)?;
    Some((Block::Item(depth, Some(text[..digits - 2].to_string()), inline(&text[digits..], spoilers)), 1))
}

/// The level of a heading and its text.
fn heading(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start_matches('#');
    let level = line.len() - text.len();
    (1..=6).contains(&level).then_some((level, text.strip_prefix(' ')?))
}

/// The length of "12. " at the start of a line.
fn number(line: &str) -> Option<usize> {
    let digits = line.bytes().take_while(u8::is_ascii_digit).count();
    (digits > 0 && line[digits..].starts_with(". ")).then_some(digits + 2)
}

fn inline(text: &str, spoilers: &mut usize) -> Vec<Piece> {
    let mut out = Vec::new();
    read(text, Look::default(), None, spoilers, &mut out);
    if out.is_empty() {
        add(&mut out, text, Look::default(), None);
    }
    out
}

fn add(out: &mut Vec<Piece>, text: &str, look: Look, link: Option<&str>) {
    if text.is_empty() && !out.is_empty() {
        return;
    }
    match out.last_mut() {
        Some(last) if last.look == look && last.link.as_deref() == link => last.text.push_str(text),
        _ => out.push(Piece { text: text.to_string(), look, link: link.map(str::to_string) }),
    }
}

fn read(text: &str, look: Look, link: Option<&str>, spoilers: &mut usize, out: &mut Vec<Piece>) {
    let mut at = 0;
    let mut plain = 0;
    while let Some(next) = text[at..].chars().next() {
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let run = rest.chars().take_while(|c| *c == next).count() * next.len_utf8();
        // What to show instead, with its look and address, and the length of the source.
        let mut found: Option<(&str, Look, Option<&str>, usize)> = None;
        match next {
            // An address is left alone, whatever it contains.
            'h' | 'H' if link.is_none() => {
                if let Some(address) = link_at(rest) {
                    at += address.trim_end_matches(['*', '_', '~', '|']).len();
                    continue;
                }
            }
            '\\' if rest[1..].starts_with(['*', '~', '|', '`']) => {
                add(out, &text[plain..at], look, link);
                (plain, at) = (at + 1, at + 2);
                continue;
            }
            '`' => {
                let end = runs(&rest[run..], '`').find(|(_, length)| *length == run).map(|(end, _)| run + end);
                if let Some(end) = end {
                    let code = &rest[run..end];
                    add(out, &text[plain..at], look, link);
                    add(out, code.trim_matches('\n'), Look { code: true, ..look }, link);
                    at += end + run;
                    plain = at;
                    continue;
                }
            }
            '*' if run <= 3 => {
                let order: &[usize] = if run == 3 { &[3, 1, 2] } else { &[run] };
                found = order.iter().find_map(|&length| {
                    let inner = &rest[length..];
                    let end = runs(inner, '*').find_map(|(end, closing)| {
                        // The outer marks are the last ones of a longer run.
                        let fits = closing == length || (closing == 3 && length < 3);
                        (fits && end > 0 && !inner[..end].ends_with(char::is_whitespace)).then_some(end + closing - length)
                    })?;
                    let look = Look { bold: look.bold || length > 1, italic: look.italic || length != 2, ..look };
                    (!inner.starts_with(char::is_whitespace)).then_some((&inner[..end], look, link, end + 2 * length))
                });
            }
            '_' | '~' if run == 2 && !(next == '_' && before.is_some_and(char::is_alphanumeric)) => {
                let inner = &rest[2..];
                let end = runs(inner, next).find(|(end, closing)| {
                    let after = inner[end + closing..].chars().next();
                    *closing == 2
                        && !inner[..*end].ends_with(char::is_whitespace)
                        && !(next == '_' && after.is_some_and(char::is_alphanumeric))
                });
                if let Some((end, _)) = end.filter(|_| !inner.starts_with(char::is_whitespace)) {
                    let look = if next == '_' { Look { underline: true, ..look } } else { Look { strike: true, ..look } };
                    found = Some((&inner[..end], look, link, end + 4));
                }
            }
            '|' if run == 2 && look.spoiler.is_none() => {
                if let Some(end) = rest[2..].find("||").filter(|end| *end > 0) {
                    *spoilers += 1;
                    found = Some((&rest[2..2 + end], Look { spoiler: Some(*spoilers), ..look }, link, end + 4));
                }
            }
            '[' | '!' if link.is_none() => {
                let start = if next == '!' { 1 } else { 0 };
                if let Some((label, address)) = rest[start..].strip_prefix('[').and_then(masked) {
                    let shown = if label.is_empty() { address } else { label };
                    found = Some((shown, look, Some(address), start + label.len() + address.len() + 4));
                }
            }
            _ => {}
        }
        if let Some((inner, look_inside, address, length)) = found {
            add(out, &text[plain..at], look, link);
            read(inner, look_inside, address, spoilers, out);
            at += length;
            plain = at;
        } else {
            // Marks without a pair stay as they are.
            at += if "*_~|`".contains(next) { run } else { next.len_utf8() };
        }
    }
    add(out, &text[plain..], look, link);
}

/// The places where `mark` repeats, with their lengths.
fn runs(text: &str, mark: char) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let start = at + text[at..].find(mark)?;
        at = start + text[start..].bytes().take_while(|byte| *byte == mark as u8).count();
        Some((start, at - start))
    })
}

/// Reads `label](address)`.
fn masked(text: &str) -> Option<(&str, &str)> {
    let (label, rest) = text.split_once("](")?;
    let address = link_at(rest)?;
    (rest[address.len()..].starts_with(')') && !label.contains(['[', '\n'])).then_some((label, address))
}

/// How large to show a text that is nothing but emoji: up to three have the size `largest`, and more are smaller.
/// None for other texts, or when `largest` is 0.
pub fn emoji_size(text: &str, largest: u8) -> Option<f32> {
    let mut count = 0;
    let mut flags = 0;
    let mut joined = false;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        match c {
            '\u{200d}' => {
                joined = true;
                continue;
            }
            '\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' => continue,
            '\u{1f1e6}'..='\u{1f1ff}' => flags += 1,
            _ if !is_emoji(c) => return None,
            _ if !joined => count += 1,
            _ => {}
        }
        joined = false;
    }
    let part = match count + flags / 2 {
        1..=3 => 1.0,
        4..=8 => 0.71,
        9..=16 => 0.52,
        _ => return None,
    };
    (largest > 0).then(|| (f32::from(largest) * part).round().max(14.0))
}

pub fn is_emoji(c: char) -> bool {
    matches!(c, '\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2300}'..='\u{23ff}' | '\u{2b00}'..='\u{2bff}')
}

/// A change made by a button of the message field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Format {
    /// The marks around the selection.
    Wrap(&'static str),
    CodeBlock,
    Heading(usize),
    Quote,
    Bullets,
    Numbers,
}

/// The new text and what is selected in it.
pub type Edited = (String, Range<usize>);

/// The marks around the selection: what they enclose, and what stays of them when this formatting is taken away.
fn wrapped(text: &str, selected: &Range<usize>, mark: &str) -> Option<(Range<usize>, usize, &'static str)> {
    let around = |mark: &str| {
        let kind = mark.chars().next().unwrap_or('*');
        let places: Vec<usize> = runs(text, kind).filter(|(_, length)| *length == mark.len()).map(|(at, _)| at).collect();
        let mut pairs = places.chunks_exact(2).map(|pair| pair[0] + mark.len()..pair[1]);
        pairs.find(|inner| inner.start <= selected.start && selected.end <= inner.end)
    };
    if let Some(inner) = around(mark) {
        return Some((inner, mark.len(), ""));
    }
    let rest = match mark {
        "*" => "**",
        "**" => "*",
        _ => return None,
    };
    around("***").map(|inner| (inner, 3, rest))
}

pub fn is_active(text: &str, selected: &Range<usize>, mark: &str) -> bool {
    wrapped(text, selected, mark).is_some()
}

pub fn apply(format: Format, text: &str, selected: Range<usize>) -> Edited {
    match format {
        Format::Wrap(mark) => match wrapped(text, &selected, mark) {
            Some((inner, length, rest)) => {
                let new = [&text[..inner.start - length], rest, &text[inner.clone()], rest, &text[inner.end + length..]].concat();
                let moved = length - rest.len();
                (new, selected.start - moved..selected.end - moved)
            }
            None => enclose(text, selected, mark, "text", mark),
        },
        Format::CodeBlock => {
            let code = dedent(text[selected.clone()].trim_matches('\n'));
            let text = [&text[..selected.start], &code, &text[selected.end..]].concat();
            let end = selected.start + code.len();
            // The marks need lines of their own.
            let before = if text[..selected.start].is_empty() || text[..selected.start].ends_with('\n') { "```\n" } else { "\n```\n" };
            let after = if text[end..].is_empty() || text[end..].starts_with('\n') { "\n```" } else { "\n```\n" };
            enclose(&text, selected.start..end, before, "code", after)
        }
        Format::Heading(level) => {
            let mark = "#".repeat(level) + " ";
            change_lines(text, selected, |_, line| match heading(line) {
                Some((old, text)) if old == level => text.to_string(),
                Some((_, text)) => mark.clone() + text,
                None => mark.clone() + line,
            })
        }
        Format::Quote => prefix(text, selected, "> "),
        Format::Bullets => prefix(text, selected, "- "),
        Format::Numbers => {
            let all = selected_lines(text, &selected).1.split('\n').filter(|line| !line.is_empty()).all(|line| number(line).is_some());
            change_lines(text, selected, |index, line| match number(line) {
                Some(length) if all => line[length..].to_string(),
                _ => format!("{}. {line}", index + 1),
            })
        }
    }
}

fn enclose(text: &str, selected: Range<usize>, before: &str, placeholder: &str, after: &str) -> Edited {
    let inner = if selected.is_empty() { placeholder } else { &text[selected.clone()] };
    let start = selected.start + before.len();
    ([&text[..selected.start], before, inner, after, &text[selected.end..]].concat(), start..start + inner.len())
}

fn prefix(text: &str, selected: Range<usize>, mark: &str) -> Edited {
    let all = selected_lines(text, &selected).1.split('\n').filter(|line| !line.is_empty()).all(|line| line.starts_with(mark));
    change_lines(text, selected, |_, line| match line.strip_prefix(mark) {
        Some(rest) if all => rest.to_string(),
        Some(_) => line.to_string(),
        None => mark.to_string() + line,
    })
}

/// The start of the first selected line, and all selected lines in full.
fn selected_lines<'a>(text: &'a str, selected: &Range<usize>) -> (usize, &'a str) {
    let start = text[..selected.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[selected.end..].find('\n').map_or(text.len(), |at| selected.end + at);
    (start, &text[start..end])
}

/// Changes the selected lines, except the empty ones between others. `change` gets the number of the line.
fn change_lines(text: &str, selected: Range<usize>, mut change: impl FnMut(usize, &str) -> String) -> Edited {
    let (start, old) = selected_lines(text, &selected);
    let mut index = 0;
    let lines = old.split('\n').map(|line| {
        if line.is_empty() && !old.trim_matches('\n').is_empty() {
            return String::new();
        }
        index += 1;
        change(index - 1, line)
    });
    let new = lines.collect::<Vec<_>>().join("\n");
    let end = start + old.len();
    let cursor = (selected.start + new.len()).saturating_sub(old.len()).clamp(start, start + new.len());
    let mark = if selected.is_empty() { cursor..cursor } else { start..start + new.len() };
    let edited = [&text[..start], &new, &text[end..]].concat();
    // Taking marks away can leave the cursor inside of a letter.
    let at = (0..=mark.start).rev().find(|at| edited.is_char_boundary(*at)).unwrap_or(0);
    (edited, at..if selected.is_empty() { at } else { mark.end })
}

/// Removes the indentation shared by all lines.
pub fn dedent(text: &str) -> String {
    let indent = |line: &str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let shared = text.split('\n').filter(|line| !line.trim().is_empty()).map(indent).min().unwrap_or(0);
    if shared == 0 {
        return text.to_string();
    }
    text.split('\n').map(|line| if line.trim().is_empty() { "" } else { &line[shared..] }).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes blocks down in a short form, to compare them at a glance.
    fn show(blocks: &[Block]) -> String {
        let pieces = |pieces: &[Piece]| {
            let show = |piece: &Piece| {
                let Look { bold, italic, underline, strike, code, spoiler } = piece.look;
                let marks = [
                    (bold, "b"),
                    (italic, "i"),
                    (underline, "u"),
                    (strike, "s"),
                    (code, "c"),
                    (spoiler.is_some(), "h"),
                    (piece.link.is_some(), "l"),
                ];
                let marks: String = marks.iter().filter(|mark| mark.0).map(|mark| mark.1).collect();
                if marks.is_empty() {
                    piece.text.clone()
                } else {
                    format!("{marks}({})", piece.text)
                }
            };
            pieces.iter().map(show).collect::<String>()
        };
        let show = |block: &Block| match block {
            Block::Text(text) => pieces(text),
            Block::Heading(level, text) => format!("h{level}:{}", pieces(text)),
            Block::Quote(inner) => format!("q[{}]", show(inner)),
            Block::Item(depth, number, text) => format!("{depth}{}:{}", number.as_deref().unwrap_or("-"), pieces(text)),
            Block::Code(language, code) => format!("{language}<{code}>"),
            Block::Rule => "---".into(),
        };
        blocks.iter().map(show).collect::<Vec<_>>().join("/")
    }

    #[test]
    fn formatting_is_read_like_in_the_tauri_client() {
        let read = |text| show(&parse(text));
        assert_eq!(read("**ala** ma *kota* i __psa__ ~~nie~~ ||tak||"), "b(ala) ma i(kota) i u(psa) s(nie) h(tak)");
        assert_eq!(read("***obie*** **a *b*** ***a** b*"), "bi(obie) b(a )bi(b) bi(a)i( b)");
        assert_eq!(read("**dwie\nlinie**"), "b(dwie\nlinie)");
        assert_eq!(read("`a*b*` ||**x** żółw||"), "c(a*b*) bh(x)h( żółw)");
        assert_eq!(read("# Tytuł\n## *Mały*\ntekst"), "h1:Tytuł/h2:i(Mały)/tekst");
        assert_eq!(read("> cytat\n> - punkt\npo\n\nakapit"), "q[cytat/0-:punkt]/po/akapit");
        assert_eq!(read("- a\n  - b\n1. c\n---"), "0-:a/1-:b/01:c/---");
        assert_eq!(read("```rust\nlet a = **b;\n\nx\n```\npo"), "rust<let a = **b;\n\nx>/po");
        assert_eq!(read("[Luna](https://a.pl/x_(y)) https://a.pl/__x__ **https://b.pl**"), "l(Luna) https://a.pl/__x__ b(https://b.pl)");
    }

    #[test]
    fn ordinary_texts_stay_as_they_are() {
        for text in [
            "",
            "żółw",
            "2 * 3 * 4",
            "a ** b ** c",
            "¯\\_(ツ)_/¯",
            "snake__case__name",
            "#kanał",
            ">:(",
            "||",
            "a || b",
            "``` otwarte",
            "*",
            "****",
            "~~ x ~~",
            "-1",
            "3.14",
            "a\nb",
        ] {
            assert_eq!(show(&parse(text)), text);
            assert!(text.contains('\n') || !is_formatted(text), "{text}");
        }
        assert_eq!(show(&parse(r"\*bez\*")), "*bez*");
    }

    #[test]
    fn buttons_add_and_remove_marks() {
        let wrap = |mark, text: &str, selected| apply(Format::Wrap(mark), text, selected);
        assert_eq!(wrap("**", "a żó b", 2..6), ("a **żó** b".into(), 4..8));
        assert_eq!(wrap("**", "a **żó** b", 4..8), ("a żó b".into(), 2..6));
        assert_eq!(wrap("||", "", 0..0), ("||text||".into(), 2..6));
        assert_eq!(wrap("*", "**a**", 2..3), ("***a***".into(), 3..4));
        assert_eq!(wrap("*", "***a***", 3..4), ("**a**".into(), 2..3));
        assert_eq!(wrap("**", "***a***", 3..4), ("*a*".into(), 1..2));
        assert!(is_active("__a__ b", &(3..3), "__") && !is_active("__a__ b __c__", &(6..6), "__"));

        let all = |format, text: &str| apply(format, text, 0..text.len()).0;
        assert_eq!(all(Format::Quote, "a\n\nb"), "> a\n\n> b");
        assert_eq!(all(Format::Quote, "> a\n\n> b"), "a\n\nb");
        assert_eq!(all(Format::Bullets, "- a\nb"), "- a\n- b");
        assert_eq!(all(Format::Numbers, "a\n\nb"), "1. a\n\n2. b");
        assert_eq!(all(Format::Numbers, "1. a\n2. b"), "a\nb");
        assert_eq!(all(Format::Heading(2), "# a"), "## a");
        assert_eq!(all(Format::Heading(2), "## a"), "a");
        assert_eq!(apply(Format::Heading(1), "", 0..0), ("# ".into(), 2..2));
        assert_eq!(apply(Format::Bullets, "- żó", 1..1), ("żó".into(), 0..0));
        assert_eq!(apply(Format::CodeBlock, "x\n  a\n    b\n", 2..12), ("x\n```\na\n  b\n```".into(), 6..11));
        assert_eq!(apply(Format::CodeBlock, "ab", 1..1), ("a\n```\ncode\n```\nb".into(), 6..10));
        assert_eq!(apply(Format::CodeBlock, "", 0..0), ("```\ncode\n```".into(), 4..8));
    }

    #[test]
    fn only_emoji_are_shown_large() {
        assert_eq!(emoji_size("😀", 42), Some(42.0));
        assert_eq!(emoji_size("👨‍👩‍👧 🇵🇱 👍🏽", 42), Some(42.0));
        assert_eq!(emoji_size(&"😀".repeat(4), 42), Some(30.0));
        assert_eq!(emoji_size(&"😀".repeat(9), 42), Some(22.0));
        assert_eq!((emoji_size("😀", 0), emoji_size("😀", 64), emoji_size(&"😀".repeat(9), 16)), (None, Some(64.0), Some(14.0)));
        assert_eq!((emoji_size("a 😀", 42), emoji_size("", 42), emoji_size(&"😀".repeat(17), 42)), (None, None, None));
    }
}
