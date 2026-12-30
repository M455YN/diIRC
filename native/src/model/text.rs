//! Work with the text of messages: cutting long ones, finding mentions, removing codes of colours.

pub fn is_channel(target: &str) -> bool {
    target.starts_with(['#', '&'])
}

/// Splits text that would not fit into one 512-byte IRC line, preferring spaces.
pub fn split_message(text: &str, max: usize) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut rest = text;
    while rest.len() > max {
        let limit = (0..=max).rev().find(|i| rest.is_char_boundary(*i)).unwrap_or(0);
        let at = rest[..limit].rfind(' ').filter(|i| *i > 0).unwrap_or(limit);
        parts.push(&rest[..at]);
        rest = rest[at..].trim_start();
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

pub fn mentions(text: &str, nick: &str, words: &[String]) -> bool {
    split_mentions(text, nick, words).iter().any(|(mention, _)| *mention)
}

/// Cuts text into parts, marking the ones that are `nick` (with the comma or colon that follows it) or one of the `words`.
pub fn split_mentions<'a>(text: &'a str, nick: &str, words: &[String]) -> Vec<(bool, &'a str)> {
    let in_nick = |c: char| c.is_alphanumeric() || "-[]\\`_^{}|".contains(c);
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let find = |at: usize, name: &str, belongs: &dyn Fn(char) -> bool| {
        let end = at + length_of(&text[at..], name)?;
        let is_whole = !text[..at].ends_with(belongs) && !text[end..].starts_with(belongs);
        (is_whole && end > at).then_some(end)
    };
    let mut parts = Vec::new();
    let (mut plain, mut at) = (0, 0);
    while let Some(c) = text[at..].chars().next() {
        let own = find(at, nick, &in_nick).map(|end| end + usize::from(text[end..].starts_with([',', ':'])));
        match own.into_iter().chain(words.iter().filter_map(|word| find(at, word, &in_word))).max() {
            Some(end) => {
                if plain < at {
                    parts.push((false, &text[plain..at]));
                }
                parts.push((true, &text[at..end]));
                (plain, at) = (end, end);
            }
            None => at += c.len_utf8(),
        }
    }
    if plain < text.len() {
        parts.push((false, &text[plain..]));
    }
    parts
}

/// The length of `name` at the start of `text`, in any case of letters.
fn length_of(text: &str, name: &str) -> Option<usize> {
    let mut chars = text.chars();
    let fits = name.chars().all(|c| chars.next().is_some_and(|other| c == other || c.to_lowercase().eq(other.to_lowercase())));
    fits.then(|| text.len() - chars.as_str().len())
}

/// Removes mIRC formatting (bold, colours, ...).
pub fn strip_irc_codes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{3}' => {
                let digits = |chars: &mut std::iter::Peekable<std::str::Chars>| {
                    (0..2).filter(|_| chars.next_if(char::is_ascii_digit).is_some()).count()
                };
                if digits(&mut chars) > 0 {
                    let mut ahead = chars.clone();
                    if ahead.next() == Some(',') && ahead.next().is_some_and(|c| c.is_ascii_digit()) {
                        chars.next();
                        digits(&mut chars);
                    }
                }
            }
            '\u{2}' | '\u{f}' | '\u{11}' | '\u{16}' | '\u{1d}' | '\u{1e}' | '\u{1f}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// A text as it can be compared: some channels remove colours.
pub fn plain(text: &str) -> String {
    strip_irc_codes(text).trim().to_string()
}

pub fn with_reason(text: String, reason: Option<String>) -> String {
    match reason.filter(|r| !r.is_empty()) {
        Some(reason) => format!("{text} ({reason})"),
        None => text,
    }
}
