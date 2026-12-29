//! Shows times the way the user chose, with the patterns of date-fns that the Tauri client uses.

use chrono::{Datelike, NaiveDateTime, Timelike};

const MONTHS: [[&str; 12]; 2] = [
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"],
    ["stycznia", "lutego", "marca", "kwietnia", "maja", "czerwca", "lipca", "sierpnia", "września", "października", "listopada", "grudnia"],
];
const SHORT_MONTHS: [[&str; 12]; 2] = [
    ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"],
    ["sty", "lut", "mar", "kwi", "maj", "cze", "lip", "sie", "wrz", "paź", "lis", "gru"],
];
/// From Monday.
const DAYS: [[&str; 7]; 2] = [
    ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"],
    ["poniedziałek", "wtorek", "środa", "czwartek", "piątek", "sobota", "niedziela"],
];

/// Fills in a pattern such as `d MMM yyyy, HH:mm`. Text in single quotes and unknown letters stay as they are.
pub fn show(time: &NaiveDateTime, pattern: &str, polish: bool) -> String {
    let language = usize::from(polish);
    let hour = if time.hour() % 12 == 0 { 12 } else { time.hour() % 12 };
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(letter) = rest.chars().next() {
        if letter == '\'' {
            let text = &rest[1..];
            let end = text.find('\'').unwrap_or(text.len());
            // Two quotes stand for one.
            out += if end == 0 && !text.is_empty() { "'" } else { &text[..end] };
            rest = text.get(end + 1..).unwrap_or_default();
            continue;
        }
        let count = rest.chars().take_while(|c| *c == letter).count();
        let (token, after) = rest.split_at(count * letter.len_utf8());
        rest = after;
        let number = |value: u32| format!("{value:0count$}");
        out += &match (letter, count) {
            ('y', 2) => format!("{:02}", time.year().rem_euclid(100)),
            ('y', 1..=4) => format!("{:0count$}", time.year()),
            ('M', 1 | 2) => number(time.month()),
            ('M', 3) => SHORT_MONTHS[language][time.month0() as usize].into(),
            ('M', 4) => MONTHS[language][time.month0() as usize].into(),
            ('d', 1 | 2) => number(time.day()),
            ('E', 4) => DAYS[language][time.weekday().num_days_from_monday() as usize].into(),
            ('E', 1..=3) => DAYS[language][time.weekday().num_days_from_monday() as usize].chars().take(3).collect(),
            ('H', 1 | 2) => number(time.hour()),
            ('h', 1 | 2) => number(hour),
            ('m', 1 | 2) => number(time.minute()),
            ('s', 1 | 2) => number(time.second()),
            ('a', 1..=3) => if time.hour() < 12 { "AM" } else { "PM" }.into(),
            _ => token.into(),
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns_are_filled_in_like_in_the_tauri_client() {
        let time = |text| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S").unwrap();
        let evening = time("2026-08-05 23:07:09");
        let english = |pattern| show(&evening, pattern, false);
        assert_eq!(english("d MMM yyyy, HH:mm"), "5 Aug 2026, 23:07");
        assert_eq!(show(&evening, "d MMM yyyy, HH:mm", true), "5 sie 2026, 23:07");
        assert_eq!(english("MM/dd/yyyy, h:mm a"), "08/05/2026, 11:07 PM");
        assert_eq!(show(&time("2026-08-05 00:07:09"), "h:m:s a", false), "12:7:9 AM");
        assert_eq!(show(&evening, "EEEE, d MMMM yy", true), "środa, 5 sierpnia 26");
        assert_eq!(english("'at' H ''x'' żó"), "at 23 'x' żó");
        assert_eq!((english("'open").as_str(), english("'").as_str(), english("").as_str()), ("open", "", ""));
    }
}
