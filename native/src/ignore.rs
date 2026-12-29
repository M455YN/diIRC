//! Who is ignored, with the masks of `src/lib/ignore.ts`: `nick`, `nick!user@host`, `user@host`, `@host`, `*` and `?`.

/// `address` is `user@host`, or empty when it is not known.
pub fn is_ignored(masks: &[String], nick: &str, address: &str) -> bool {
    let (user, host) = address.split_once('@').unwrap_or(("", address));
    let subject = format!("{nick}!{user}@{host}").to_lowercase();
    masks.iter().map(|mask| mask.trim()).filter(|mask| !mask.is_empty()).any(|mask| fits(&full(mask).to_lowercase(), &subject))
}

fn full(mask: &str) -> String {
    if mask.contains('!') {
        mask.to_string()
    } else if mask.contains('@') {
        format!("*!{}{mask}", if mask.starts_with('@') { "*" } else { "" })
    } else {
        format!("{mask}!*@*")
    }
}

/// Goes back only to the last `*`, so a mask cannot take long on purpose.
fn fits(mask: &str, text: &str) -> bool {
    let (mask, text): (Vec<char>, Vec<char>) = (mask.chars().collect(), text.chars().collect());
    let (mut m, mut t) = (0, 0);
    let mut star = None;
    while t < text.len() {
        match mask.get(m) {
            Some('*') => {
                star = Some((m, t));
                m += 1;
            }
            Some(c) if *c == '?' || *c == text[t] => {
                m += 1;
                t += 1;
            }
            _ => {
                let Some((at, from)) = star else { return false };
                star = Some((at, from + 1));
                m = at + 1;
                t = from + 1;
            }
        }
    }
    mask[m..].iter().all(|c| *c == '*')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_work_like_in_the_tauri_client() {
        let ignored = |mask: &str| is_ignored(&[" ".into(), mask.into()], "Al[1]", "~ally@evil.net");
        for mask in ["al[1]", "AL*", "a?[1]", "*!*@evil.net", "@evil.net", "~ally@evil.*", "*!~ally@*", "al[1]!*@*", "*"] {
            assert!(ignored(mask), "{mask}");
        }
        for mask in ["al", "al.1.", "@evil", "ally@evil.net", "*!*@good.net", "bob*", ""] {
            assert!(!ignored(mask), "{mask}");
        }
        assert!(is_ignored(&["al".into()], "al", "") && !is_ignored(&["@h".into()], "al", ""));
    }
}
