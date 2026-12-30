//! The emoji to choose from.

use std::sync::LazyLock;

pub struct Emoji {
    pub text: &'static str,
    pub id: &'static str,
    /// The name and other words to find it by.
    words: &'static str,
}

pub struct Group {
    pub id: &'static str,
    pub emoji: Vec<Emoji>,
}

pub static GROUPS: LazyLock<Vec<Group>> = LazyLock::new(|| {
    let mut groups: Vec<Group> = Vec::new();
    for line in include_str!("../assets/emoji.txt").lines().filter(|line| !line.starts_with("# ")) {
        let mut parts = line.split('\t');
        match (parts.next(), parts.next(), parts.next(), groups.last_mut()) {
            (Some(text), Some(id), Some(words), Some(group)) => group.emoji.push(Emoji { text, id, words }),
            _ => groups.push(Group { id: line.trim_start_matches('='), emoji: Vec::new() }),
        }
    }
    groups
});

/// The emoji that fit, first those whose own name starts this way.
pub fn search(query: &str, count: usize) -> Vec<&'static Emoji> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let all = || GROUPS.iter().flat_map(|group| &group.emoji);
    let first = all().filter(|emoji| emoji.id.starts_with(&query));
    let rest = all().filter(|emoji| !emoji.id.starts_with(&query) && (emoji.id.contains(&query) || emoji.words.contains(&query)));
    first.chain(rest).take(count).collect()
}

/// The unfinished `:name` at the end of a text; the colon is where it starts.
pub fn unfinished(text: &str) -> Option<(usize, &str)> {
    let start = text.rfind(':')?;
    let name = &text[start + 1..];
    let fits = name.len() >= 2 && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"_+-".contains(&byte));
    (fits && text[..start].chars().next_back().is_none_or(char::is_whitespace)).then_some((start, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_are_found_by_name() {
        assert_eq!(GROUPS.len(), 8);
        assert!(GROUPS.iter().all(|group| group.emoji.len() > 50));
        assert_eq!(search("SMIL", 1)[0].id, "smiley");
        assert!(search("happy", 8).iter().any(|emoji| emoji.text == "😀"));
        assert!(search(" ", 8).is_empty() && search("brak takiego", 8).is_empty());

        assert_eq!(unfinished("ala :smi"), Some((4, "smi")));
        assert_eq!(
            (unfinished(":s"), unfinished("http://a"), unfinished("12:30"), unfinished(":a b"), unfinished("")),
            (None, None, None, None, None)
        );
    }
}
