//! Lines about people who come, go and change their names: hides them and folds many into one,
//! like `event-lines.ts` of the Tauri client.

/// In the order they are listed in a folded line, and in `Client::events`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Join,
    Part,
    Quit,
    Nick,
    Kick,
}

/// How many events in a row make one line, and how many names each part of it shows.
const FOLD: usize = 3;

/// What happened to whom, or None for other lines. The lines are always in English.
pub fn read(text: &str) -> Option<(Kind, String)> {
    let (nick, rest) = text.split_once(' ')?;
    let kind = match rest {
        "has joined" => Kind::Join,
        _ if rest == "has left" || rest.starts_with("has left (") => Kind::Part,
        _ if rest == "has quit" || rest.starts_with("has quit (") => Kind::Quit,
        _ if rest.starts_with("was kicked from ") => Kind::Kick,
        _ => return Some((Kind::Nick, format!("{nick} → {}", rest.strip_prefix("is now known as ")?))),
    };
    Some((kind, nick.to_string()))
}

/// What takes the place of a line.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    AsIs,
    Hidden,
    /// This line and the hidden ones after it.
    Folded(String),
}

/// `lines` has None for messages. `first_new` stays as it is, because it is marked in the chat.
pub fn arrange<'a>(
    lines: impl Iterator<Item = Option<&'a str>>,
    shown: &[bool; 5],
    fold: bool,
    first_new: Option<usize>,
    polish: bool,
) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut run: Vec<(usize, Kind, String)> = Vec::new();
    let end = |rows: &mut Vec<Row>, run: &mut Vec<(usize, Kind, String)>| {
        if fold && run.len() >= FOLD {
            for (index, ..) in &*run {
                rows[*index] = Row::Hidden;
            }
            rows[run[0].0] = Row::Folded(summary(run, polish));
        }
        run.clear();
    };
    for (index, line) in lines.enumerate() {
        rows.push(Row::AsIs);
        match line.and_then(read).filter(|_| first_new != Some(index)) {
            Some((kind, _)) if !shown[kind as usize] => rows[index] = Row::Hidden,
            Some((kind, name)) => run.push((index, kind, name)),
            None => end(&mut rows, &mut run),
        }
    }
    end(&mut rows, &mut run);
    rows
}

fn summary(run: &[(usize, Kind, String)], polish: bool) -> String {
    let parts = [
        (Kind::Join, "joined", "dołączyli"),
        (Kind::Part, "left", "wyszli"),
        (Kind::Quit, "quit", "wyszli z sieci"),
        (Kind::Nick, "changed nick", "zmienili nick"),
        (Kind::Kick, "kicked", "wyrzuceni"),
    ];
    let parts = parts.into_iter().filter_map(|(kind, en, pl)| {
        let mut names: Vec<&str> = Vec::new();
        for (_, _, name) in run.iter().filter(|event| event.1 == kind) {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        let more = names.len().saturating_sub(FOLD);
        names.truncate(FOLD);
        let more = if more > 0 { format!(" +{more}") } else { String::new() };
        (!names.is_empty()).then(|| format!("{}{more} {}", names.join(", "), if polish { pl } else { en }))
    });
    parts.collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_hidden_or_folded_but_messages_and_the_first_new_line_stay() {
        let lines = [
            "a has joined",
            "",
            "b has joined",
            "c has quit (Ping (60 s))",
            "x is now known as y",
            "b has joined",
            "d has left",
            "ala changed the topic to: b has left",
        ];
        let arrange =
            |shown: [bool; 5], fold, new| arrange(lines.iter().map(|line| (!line.is_empty()).then_some(*line)), &shown, fold, new, true);
        assert!(arrange([true; 5], false, None).iter().all(|row| *row == Row::AsIs));
        let folded = arrange([true; 5], true, None);
        assert_eq!(
            folded[..3],
            [Row::AsIs, Row::AsIs, Row::Folded("b dołączyli · d wyszli · c wyszli z sieci · x → y zmienili nick".into())]
        );
        assert!(folded[3..7].iter().all(|row| *row == Row::Hidden) && folded[7] == Row::AsIs);

        let no_joins = arrange([false, true, true, true, true], true, Some(5));
        let expected = [Row::Hidden, Row::AsIs, Row::Hidden, Row::AsIs, Row::AsIs, Row::AsIs, Row::AsIs, Row::AsIs];
        assert_eq!(no_joins, expected, "too few on both sides of the first new line, which is shown");
    }

    #[test]
    fn a_folded_line_names_three_people() {
        let lines = ["a", "b", "c", "d", "e"].map(|nick| format!("{nick} has joined"));
        let rows = arrange(lines.iter().map(|line| Some(line.as_str())), &[true; 5], true, None, false);
        assert_eq!(rows[0], Row::Folded("a, b, c +2 joined".into()));
    }
}
