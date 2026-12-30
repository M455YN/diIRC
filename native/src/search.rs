//! Searching the history of a conversation, with the filters of the Tauri client (`src/lib/search/search-query.ts`):
//! words, "phrases", -exclusions, /regexes/, from:, mentions:, before:, after: and during:.

use std::collections::VecDeque;
use std::io;
use std::ops::Range;

use chrono::{Days, Local, NaiveDate};
use regex::{Regex, RegexBuilder};

use crate::history::History;
use crate::model::Line;

pub const FIELD_ID: &str = "search";
pub const RESULTS_ID: &str = "search-results";
/// What each filter is followed by.
pub const FILTERS: [&str; 5] = ["from:", "mentions:", "before:", "after:", "during:"];
/// shortcut: more matches are only counted, and a filter narrows them down; read them in parts to show them all.
const KEPT: usize = 1000;
/// How many results are drawn at first, and how many more each time the end comes into view.
pub const PAGE: usize = 50;

#[derive(Debug, Clone)]
pub enum Do {
    Open,
    Close,
    Input(String),
    Submit,
    /// Closes the suggestions.
    Hide,
    /// Moves to the next suggestion, or to the one before.
    Move(bool),
    Pick(usize),
    Month(NaiveDate),
    Day(NaiveDate),
    /// The user stopped typing.
    Due(u64),
    Found(u64, Result<Found, String>),
    Turn,
    More,
    /// Removes a filter by its place in the query.
    Remove(Range<usize>),
    GoTo(usize),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Found {
    pub hits: Vec<Hit>,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub nick: String,
    pub time: String,
    pub text: String,
}

/// The open search. It belongs to one conversation, and starts again when another one is opened.
pub struct Window {
    pub text: String,
    pub query: Query,
    pub hidden: bool,
    pub chosen: usize,
    /// The first day of the month in the calendar.
    pub month: NaiveDate,
    pub newest: bool,
    pub shown: usize,
    pub searching: bool,
    /// None while there is nothing to look for.
    pub found: Option<Result<Found, String>>,
    /// Grows with every change, so that older timers and answers do nothing.
    pub run: u64,
    /// The id of the server and the conversation.
    pub place: (String, String),
}

/// What fits the word being written.
#[derive(Debug, PartialEq)]
pub enum Popup {
    Filters(Vec<usize>),
    /// Nicks and real names, for `from:` or `mentions:`.
    People(&'static str, Vec<(String, String)>),
    Day(&'static str),
}

impl Window {
    pub fn new(place: (String, String)) -> Self {
        let today = Local::now().date_naive();
        Self {
            text: String::new(),
            query: Query::default(),
            hidden: false,
            chosen: 0,
            month: first_day(today),
            newest: true,
            shown: PAGE,
            searching: false,
            found: None,
            run: 0,
            place,
        }
    }

    pub fn write(&mut self, text: String) {
        self.query = Query::new(&text, Local::now().date_naive());
        self.text = text;
        self.hidden = false;
        self.chosen = 0;
    }

    /// Suggestions follow the end of the text.
    /// shortcut: a word in the middle gets none, as Iced does not tell where the cursor is.
    pub fn popup(&self, people: impl FnOnce() -> Vec<(String, String)>) -> Option<Popup> {
        let word = self.text.rsplit(' ').next().unwrap_or_default();
        // After a finished word they would only cover the results.
        if self.hidden || (word.is_empty() && !self.text.is_empty()) {
            return None;
        }
        let Some((key, value)) = word.split_once(':') else {
            let word = word.to_lowercase();
            let is_used = |filter: &str| self.query.chips.iter().any(|chip| excludes(filter, chip.filter));
            let fitting: Vec<usize> =
                (0..FILTERS.len()).filter(|index| FILTERS[*index].starts_with(&word) && !is_used(FILTERS[*index])).collect();
            return (!fitting.is_empty()).then_some(Popup::Filters(fitting));
        };
        let filter = FILTERS.into_iter().find(|filter| filter.trim_end_matches(':').eq_ignore_ascii_case(key))?;
        if !matches!(filter, "from:" | "mentions:") {
            return Some(Popup::Day(filter));
        }
        const PEOPLE: usize = 8;
        let value = value.trim_start_matches('@').to_lowercase();
        let mut people = people();
        people.retain(|(nick, real)| nick.to_lowercase().contains(&value) || real.to_lowercase().contains(&value));
        people.truncate(PEOPLE);
        Some(Popup::People(filter, people))
    }

    /// Puts a suggestion in place of the word being written.
    pub fn insert(&mut self, filter: &str, value: &str) {
        let start = self.text.rfind(' ').map_or(0, |index| index + 1);
        // Some filters rule each other out.
        let stays = |word: &&str| {
            !FILTERS.into_iter().any(|other| other != filter && excludes(filter, other) && word.to_lowercase().starts_with(other))
        };
        let before: Vec<&str> = self.text[..start].split(' ').filter(stays).collect();
        let end = if value.is_empty() { "" } else { " " };
        self.write(format!("{}{filter}{value}{end}", before.join(" ")));
    }

    pub fn remove(&mut self, range: Range<usize>) {
        let (Some(before), Some(after)) = (self.text.get(..range.start), self.text.get(range.end..)) else { return };
        self.write(format!("{} {}", before.trim_end(), after.trim_start()).trim().to_string());
    }
}

/// Whether two filters cannot be used together. The same one can be used only once.
fn excludes(one: &str, other: &str) -> bool {
    let is_edge = |filter| matches!(filter, "before:" | "after:");
    one == other || (one == "during:" && is_edge(other)) || (other == "during:" && is_edge(one))
}

pub fn first_day(day: NaiveDate) -> NaiveDate {
    chrono::Datelike::with_day(&day, 1).unwrap_or(day)
}

/// A part of the query that can be removed.
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    /// One of `FILTERS`, or nothing for words, phrases and regexes.
    pub filter: &'static str,
    pub value: String,
    pub range: Range<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct Query {
    pub chips: Vec<Chip>,
    /// All of these have to be found, and none of those.
    wanted: Vec<Regex>,
    unwanted: Vec<Regex>,
    pub sender: Option<String>,
    mention: Option<String>,
    /// Both ends belong to the range. Times are written so that later ones sort later.
    after: Option<String>,
    before: Option<String>,
}

impl Query {
    pub fn new(text: &str, today: NaiveDate) -> Self {
        let mut query = Self::default();
        for (range, token) in tokens(text) {
            let raw = &text[range.clone()];
            let mut add = |filter, value: String| {
                query.chips.retain(|chip| chip.filter.is_empty() || !excludes(filter, chip.filter));
                query.chips.push(Chip { filter, value, range: range.clone() });
            };
            let (negated, regex) = match token {
                // One that is not finished or not valid looks for nothing yet.
                Token::Regex(negated, pattern) => (negated, regex(pattern)),
                Token::Phrase(negated, phrase) => (negated, regex(&regex::escape(phrase))),
                Token::Word(true, word) => (true, regex(&regex::escape(word))),
                Token::Word(false, word) => {
                    let (key, value) = word.split_once(':').unwrap_or_default();
                    let filter = FILTERS.into_iter().find(|filter| filter.trim_end_matches(':').eq_ignore_ascii_case(key));
                    let name = value.trim_start_matches('@');
                    match filter {
                        // Filters without a value wait for one.
                        Some("from:" | "mentions:") if name.is_empty() => {}
                        Some(filter @ "from:") => {
                            add(filter, name.into());
                            query.sender = Some(name.into());
                        }
                        Some(filter @ "mentions:") => {
                            add(filter, name.into());
                            query.mention = Some(name.to_lowercase());
                        }
                        Some(filter) => {
                            let Some(day) = day(value, today) else { continue };
                            add(filter, day.to_string());
                            let (start, end) =
                                (|day: NaiveDate| Some(format!("{day} 00:00:00")), |day: NaiveDate| Some(format!("{day} 23:59:59")));
                            match filter {
                                "before:" => query.before = day.pred_opt().and_then(end),
                                "after:" => query.after = day.succ_opt().and_then(start),
                                _ => (query.after, query.before) = (start(day), end(day)),
                            }
                            // `during:` written before one of the others no longer counts.
                            let has = |filter| query.chips.iter().any(|chip| chip.filter == filter);
                            if !has("during:") {
                                query.after = query.after.take().filter(|_| has("after:"));
                                query.before = query.before.take().filter(|_| has("before:"));
                            }
                        }
                        None => {
                            add("", raw.into());
                            query.wanted.extend(regex(&regex::escape(word)));
                        }
                    }
                    continue;
                }
            };
            if let Some(regex) = regex {
                add("", raw.into());
                if negated { &mut query.unwanted } else { &mut query.wanted }.push(regex);
            }
        }
        query
    }

    pub fn is_empty(&self) -> bool {
        self.chips.is_empty()
    }

    /// `senders` are the lowercase nicks that `from:` stands for.
    fn matches(&self, nick: &str, time: &str, text: &str, senders: &[String]) -> bool {
        self.after.as_deref().is_none_or(|after| time >= after)
            && self.before.as_deref().is_none_or(|before| time <= before)
            && (self.sender.is_none() || senders.contains(&nick.to_lowercase()))
            && self.mention.as_ref().is_none_or(|mention| text.to_lowercase().contains(mention))
            && self.wanted.iter().all(|regex| regex.is_match(text))
            && !self.unwanted.iter().any(|regex| regex.is_match(text))
    }

    /// The parts of a result to mark, in order and without overlaps.
    pub fn marks(&self, text: &str) -> Vec<Range<usize>> {
        let mut found: Vec<Range<usize>> = self
            .wanted
            .iter()
            .flat_map(|regex| regex.find_iter(text))
            .map(|found| found.range())
            .filter(|range| !range.is_empty())
            .collect();
        found.sort_by_key(|range| range.start);
        let mut marks: Vec<Range<usize>> = Vec::new();
        for range in found {
            match marks.last_mut().filter(|last| range.start <= last.end) {
                Some(last) => last.end = last.end.max(range.end),
                None => marks.push(range),
            }
        }
        marks
    }
}

fn regex(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern).case_insensitive(true).build().ok()
}

enum Token<'a> {
    Regex(bool, &'a str),
    Phrase(bool, &'a str),
    Word(bool, &'a str),
}

/// Splits a query, with the place of every part. Slashes and quotes keep their spaces.
fn tokens(text: &str) -> Vec<(Range<usize>, Token<'_>)> {
    let mut tokens = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find(|c: char| !c.is_whitespace()).map(|index| at + index) {
        let negated = text[start..].starts_with('-');
        let inner = start + usize::from(negated);
        let rest = &text[inner..];
        let closed = |quote: char| rest.strip_prefix(quote)?.split_once(quote).map(|(content, _)| content);
        // Letters after the last slash are flags, but it never matters: case is always ignored. A path such as `/a/b` is a word.
        let pattern = closed('/').filter(|pattern| !pattern.is_empty() && pattern.trim() == *pattern).filter(|pattern| {
            let after = rest[pattern.len() + 2..].trim_start_matches(|c: char| c.is_ascii_lowercase());
            after.is_empty() || after.starts_with(char::is_whitespace)
        });
        let word = rest.split(char::is_whitespace).next().unwrap_or_default();
        let (token, length) = match (pattern, closed('"')) {
            (Some(pattern), _) => (
                Token::Regex(negated, pattern),
                pattern.len() + 2 + rest[pattern.len() + 2..].find(char::is_whitespace).unwrap_or(rest.len() - pattern.len() - 2),
            ),
            (_, Some(phrase)) => (Token::Phrase(negated, phrase), phrase.len() + 2),
            _ => (Token::Word(negated, word), word.len()),
        };
        at = inner + length;
        let is_empty = matches!(token, Token::Word(_, "")) || matches!(token, Token::Phrase(_, phrase) if phrase.trim().is_empty());
        if !is_empty {
            tokens.push((start..at, token));
        }
    }
    tokens
}

fn day(value: &str, today: NaiveDate) -> Option<NaiveDate> {
    match value.to_lowercase().as_str() {
        "today" => Some(today),
        "yesterday" => today.checked_sub_days(Days::new(1)),
        value => ["%Y-%m-%d", "%d.%m.%Y", "%Y/%m/%d"]
            .into_iter()
            .find_map(|format| NaiveDate::parse_from_str(value, format).ok())
            .filter(|day| *day >= NaiveDate::from_ymd_opt(1000, 1, 1).unwrap_or_default()),
    }
}

/// The nicks someone means in `from:`: those of people with that nick or real name, or with a part of it.
pub fn senders(name: &str, people: &[(String, String)]) -> Vec<String> {
    let name = name.to_lowercase();
    let find = |fits: &dyn Fn(&str) -> bool| {
        people
            .iter()
            .filter(|(nick, real)| fits(&nick.to_lowercase()) || fits(&real.to_lowercase()))
            .map(|(nick, _)| nick.to_lowercase())
            .collect::<Vec<_>>()
    };
    let mut nicks = find(&|other| other == name);
    if nicks.is_empty() {
        nicks = find(&|other| other.contains(&name));
    }
    // Someone who is not here now can still be in the history.
    nicks.push(name);
    nicks
}

/// Reads the whole history of a conversation, so it belongs outside of the UI thread. Joins, parts and the like are left out.
pub fn run(history: &History, target: &str, query: &Query, senders: &[String], newest: bool) -> io::Result<Found> {
    let mut hits = VecDeque::new();
    let mut count = 0;
    history.each(target, |entry| {
        let line = Line::new(entry);
        let Some(nick) = line.nick.filter(|nick| !line.text.is_empty() && query.matches(nick, &line.time, &line.text, senders)) else {
            return;
        };
        count += 1;
        if newest && hits.len() == KEPT {
            hits.pop_front();
        }
        if hits.len() < KEPT {
            hits.push_back(Hit { nick, time: line.time, text: line.text });
        }
    })?;
    let mut hits = Vec::from(hits);
    if newest {
        hits.reverse();
    }
    Ok(Found { hits, count })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::Entry;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 30).unwrap()
    }

    fn matches(query: &str, text: &str) -> bool {
        Query::new(query, today()).matches("Ann", "2026-12-24 18:00:00", text, &["ann".into()])
    }

    #[test]
    fn words_phrases_and_regexes_are_told_apart() {
        assert!(matches("ŻÓŁW kot", "Kot i żółw") && !matches("żółw pies", "Kot i żółw"));
        assert!(matches("\"kot i\"", "Kot i żółw") && !matches("\"i kot\"", "Kot i żółw"));
        assert!(!matches("kot -żółw", "Kot i żółw") && !matches("-\"kot i\"", "Kot i żółw") && matches("-pies", "Kot i żółw"));
        assert!(matches(r"/message \d+:/", "Message 12: x") && !matches(r"-/\d+/", "12") && matches("/KOT/i", "kot"));
        // A path and a link are plain words, and so is a pattern that has only begun.
        assert!(
            matches("/usr/bin/x", "in /usr/bin/x")
                && matches("https://a.b/c", "see https://a.b/c")
                && matches("a.c", "a.c")
                && !matches("a.c", "abc")
        );
        // Nothing to look for yet, or not a valid pattern.
        for query in ["", "  ", "-", "from:", "from:@", "before:2026-1", "/(/", "\"\""] {
            assert!(Query::new(query, today()).is_empty(), "{query}");
        }
    }

    #[test]
    fn filters_limit_the_author_and_the_time() {
        assert!(matches("from:@ann", "x") && matches("mentions:Bob", "hi bob!") && !matches("mentions:bob", "hi"));
        for (query, is_in) in [
            ("before:2026-12-24", false),
            ("before:25.12.2026", true),
            ("after:2026-12-24", false),
            ("after:2026/12/23", true),
            ("during:2026-12-24", true),
            ("DURING:2026-12-23", false),
            ("during:today", false),
            ("before:yesterday", true),
            // The later one counts.
            ("during:2026-12-01 after:2026-12-20", true),
            ("after:2026-12-29 during:2026-12-24", true),
            ("after:2026-12-29 after:2026-12-20", true),
        ] {
            assert_eq!(matches(query, "x"), is_in, "{query}");
        }
        assert!(!Query::new("from:bob", today()).matches("Ann", "", "x", &["bob".into()]));
        let people = [("Ann".to_string(), "Anna Nowak".to_string()), ("joanna".into(), String::new())];
        assert_eq!(senders("ann", &people), ["ann", "ann"]);
        assert_eq!(senders("nowak", &people), ["ann", "nowak"]);
        assert_eq!(senders("nna", &people), ["ann", "joanna", "nna"]);
    }

    #[test]
    fn suggestions_and_chips_change_the_query() {
        let mut window = Window::new(Default::default());
        let people = || vec![("Ann".to_string(), "Anna Nowak".to_string()), ("Bob".into(), String::new())];
        assert_eq!(window.popup(people), Some(Popup::Filters(vec![0, 1, 2, 3, 4])));
        window.write("kot fr".into());
        assert_eq!(window.popup(people), Some(Popup::Filters(vec![0])));
        window.insert("from:", "");
        assert_eq!(window.text, "kot from:");
        window.write(window.text.clone() + "now");
        assert_eq!(window.popup(people), Some(Popup::People("from:", vec![people()[0].clone()])));
        window.insert("from:", "Ann");
        assert_eq!((window.text.as_str(), window.popup(people)), ("kot from:Ann ", None));
        window.write(window.text.clone() + "after:");
        assert_eq!(window.popup(people), Some(Popup::Day("after:")));
        window.insert("after:", "2026-12-01");
        window.write(window.text.clone() + "du");
        assert_eq!(window.popup(people), None);
        window.insert("during:", "2026-12-24");
        assert_eq!(window.text, "kot from:Ann during:2026-12-24 ");
        let range = window.query.chips[1].range.clone();
        window.remove(range);
        assert_eq!(window.text, "kot during:2026-12-24");
        window.remove(5..900);
    }

    #[test]
    fn marks_fall_on_whole_letters_and_do_not_overlap() {
        let marked = |query: &str, text: &str| {
            Query::new(query, today()).marks(text).into_iter().map(|range| text[range].to_string()).collect::<Vec<_>>()
        };
        assert_eq!(marked("żółw łw. kot -x", "İ Żółw. kotKOT"), ["Żółw.", "kotKOT"]);
        assert!(marked("/a*/", "bbb").is_empty());
    }

    #[test]
    fn the_whole_history_is_searched_and_the_newest_come_first() {
        let root = std::env::temp_dir().join(format!("luna-search-{}", crate::servers::new_id()));
        let history = History::new(root.join("old"), root.join("logs"));
        let entry = |sender: &str, n: usize, text: String| Entry {
            time: format!("2026-12-24 {:02}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60),
            sender: sender.into(),
            text,
            ..Entry::default()
        };
        std::fs::create_dir_all(root.join("logs")).unwrap();
        let log: String = (0..KEPT + 5).map(|n| format!("[{}] <Ann> \u{2}kot\u{2} {n}\n", entry("", n, String::new()).time)).collect();
        std::fs::write(root.join("logs/#a.log"), log).unwrap();
        history.append("#a", &entry("System", 9000, "kot joined".into()), false).unwrap();
        history.append("#a", &entry("Bob", 9001, "pies".into()), true).unwrap();
        let search = |query: &str, newest| run(&history, "#a", &Query::new(query, today()), &["bob".into()], newest).unwrap();
        let newest = search("kot", true);
        assert_eq!((newest.count, newest.hits.len(), newest.hits[0].text.as_str()), (KEPT + 5, KEPT, "kot 1004"));
        assert_eq!(search("kot", false).hits[0].text, "kot 0");
        assert_eq!(search("from:bob", true).hits.iter().map(|hit| hit.text.as_str()).collect::<Vec<_>>(), ["pies"]);
        assert_eq!(run(&history, "#none", &Query::new("x", today()), &[], true).unwrap(), Found::default());
        std::fs::remove_dir_all(root).unwrap();
    }
}
