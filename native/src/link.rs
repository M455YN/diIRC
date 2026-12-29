//! Links in messages: finding them, judging their address and opening them in the browser.

/// Splits a text into links (true) and what is between them.
pub fn split_links(text: &str) -> Vec<(bool, &str)> {
    let lower = text.to_ascii_lowercase();
    let mut parts = Vec::new();
    let (mut plain, mut from) = (0, 0);
    while let Some(start) = lower[from..].find("http").map(|index| from + index) {
        from = start + 4;
        let Some(link) = link_at(&text[start..]) else { continue };
        if plain < start {
            parts.push((false, &text[plain..start]));
        }
        parts.push((true, link));
        plain = start + link.len();
        from = plain;
    }
    if plain < text.len() {
        parts.push((false, &text[plain..]));
    }
    parts
}

/// The link a text starts with.
pub fn link_at(text: &str) -> Option<&str> {
    let starts = |scheme: &&str| text.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme));
    let scheme = ["http://", "https://"].into_iter().find(starts)?;
    let end = text.find(|c: char| c.is_whitespace() || c.is_control() || "<>\"".contains(c)).unwrap_or(text.len());
    let link = without_punctuation(&text[..end]);
    (link.len() > scheme.len()).then_some(link)
}

/// The full stop or bracket after a link belongs to the sentence, unless the bracket was opened in the link.
fn without_punctuation(mut link: &str) -> &str {
    while let Some(last) = link.chars().last() {
        let count = |c| link.matches(c).count();
        let outside = match last {
            ')' => count(')') > count('('),
            ']' => count(']') > count('['),
            _ => ".,;:!?'”’…»".contains(last),
        };
        if !outside {
            break;
        }
        link = &link[..link.len() - last.len_utf8()];
    }
    link
}

/// The host in lowercase, without the user, password and port.
pub fn host(link: &str) -> String {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    let authority = rest.split(['/', '\\', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    // An IPv6 address has colons inside its brackets.
    let end = host.rfind(']').map_or(0, |index| index + 1);
    host[..host[end..].find(':').map_or(host.len(), |index| end + index)].to_lowercase()
}

/// Raw IP addresses and look-alike letters deserve a second look.
pub fn is_suspicious(host: &str) -> bool {
    host.starts_with('[') || host.contains("xn--") || !host.is_ascii() || host.chars().all(|c| c.is_ascii_digit() || c == '.')
}

/// Opens a link in the default browser. The callers let only http and https through.
pub fn open(link: &str) -> std::io::Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else {
        std::process::Command::new("xdg-open")
    };
    let mut child = command.arg(link).spawn()?;
    // Waiting elsewhere keeps the window responsive and leaves no dead process on Linux.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_found_without_the_punctuation_around_them() {
        let links = |text| split_links(text).into_iter().filter(|part| part.0).map(|part| part.1).collect::<Vec<_>>();
        assert_eq!(split_links("zobacz https://a.pl/x?y=1, żółw"), [(false, "zobacz "), (true, "https://a.pl/x?y=1"), (false, ", żółw")]);
        assert_eq!(links("(http://a.pl) i HTTPS://B.pl/A_(b)."), ["http://a.pl", "HTTPS://B.pl/A_(b)"]);
        assert_eq!(links("<https://a.pl>„http://b.pl”"), ["https://a.pl", "http://b.pl"]);
        assert!(links("http https:// http://... ftp://a.pl javascript:alert(1)").is_empty());
        assert!(split_links("").is_empty());
    }

    #[test]
    fn the_real_host_is_shown_and_judged() {
        assert_eq!(host("https://Example.com:8080/a@b"), "example.com");
        assert_eq!(host("https://bank.pl@evil.com/bank.pl"), "evil.com");
        assert_eq!(host("http://user:pass@[::1]:80/"), "[::1]");
        assert_eq!(host("https://a.pl?x=@b.pl"), "a.pl");
        for bad in ["127.0.0.1", "2130706433", "[::1]", "xn--pypal-4ve.com", "pаypal.com"] {
            assert!(is_suspicious(bad), "{bad}");
        }
        assert!(!is_suspicious("4chan.org"));
    }
}
