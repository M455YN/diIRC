//! Reads what a web page or a tweet says about itself.

use reqwest::Url;
use std::collections::HashMap;

use super::download::is_allowed;

pub const AVATARS: &str = "https://pbs.twimg.com/profile_images/";
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    pub site: String,
    pub title: String,
    pub description: String,
    pub image: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tweet {
    pub name: String,
    pub handle: String,
    pub text: String,
    pub avatar: Option<String>,
    /// A photo, several joined into one, or a frame of the video.
    pub image: Option<String>,
    pub is_video: bool,
    /// Seconds since 1970.
    pub time: i64,
    pub likes: u64,
    pub replies: u64,
}

pub fn tweet(json: &[u8]) -> Option<Tweet> {
    let json: serde_json::Value = serde_json::from_slice(json).ok()?;
    let tweet = json.get("tweet")?;
    let text = |path: &str| tweet.pointer(path).and_then(|value| value.as_str()).map(String::from);
    let number = |path: &str| tweet.pointer(path).and_then(|value| value.as_u64()).unwrap_or_default();
    let video = text("/media/videos/0/thumbnail_url");
    Some(Tweet {
        name: text("/author/name")?,
        handle: text("/author/screen_name")?,
        text: text("/text")?,
        avatar: text("/author/avatar_url"),
        is_video: video.is_some(),
        image: video.or_else(|| text("/media/mosaic/formats/jpeg")).or_else(|| text("/media/photos/0/url")),
        time: number("/created_timestamp") as i64,
        likes: number("/likes"),
        replies: number("/replies"),
    })
}

/// Reads what a page says about itself for previews.
pub fn describe(address: &Url, html: &str) -> Option<Page> {
    // Lowercasing only ASCII keeps all positions.
    let lower = html.to_ascii_lowercase();
    let mut found: HashMap<String, String> = HashMap::new();
    let mut from = 0;
    while let Some(start) = lower[from..].find("<meta").map(|index| from + index + 5) {
        let (attributes, end) = attributes(&html[start..]);
        from = start + end;
        let value = |name| attributes.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, value)| *value);
        if let (Some(name), Some(content)) = (value("property").or(value("name")), value("content")) {
            found.entry(name.to_ascii_lowercase()).or_insert_with(|| plain(content));
        }
    }
    let title = || {
        let start = lower.find("<title")?;
        let start = start + lower[start..].find('>')? + 1;
        Some(plain(&html[start..start + lower[start..].find("</title")?]))
    };
    let mut take = |names: [&str; 2]| names.into_iter().find_map(|name| found.remove(name).filter(|text| !text.is_empty()));
    let host = address.host_str().unwrap_or_default();
    let page = Page {
        title: take(["og:title", "twitter:title"]).or_else(title).unwrap_or_default(),
        description: take(["og:description", "description"]).unwrap_or_default(),
        image: take(["og:image", "twitter:image"]).and_then(|link| address.join(&link).ok()).filter(is_allowed).map(String::from),
        site: take(["og:site_name", ""]).unwrap_or_else(|| host.strip_prefix("www.").unwrap_or(host).to_string()),
    };
    (!page.title.is_empty() || !page.description.is_empty() || page.image.is_some()).then_some(page)
}

/// The attributes of a tag, from after its name, and where it ends.
fn attributes(tag: &str) -> (Vec<(&str, &str)>, usize) {
    let mut attributes = Vec::new();
    let mut rest = tag;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
        if rest.is_empty() || rest.starts_with('>') {
            return (attributes, tag.len() - rest.len());
        }
        let end = rest.find(|c: char| c.is_whitespace() || "=>".contains(c)).unwrap_or(rest.len());
        let name = &rest[..end];
        rest = rest[end..].trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            attributes.push((name, ""));
            continue;
        };
        rest = value.trim_start();
        let quote = rest.chars().next().filter(|c| "\"'".contains(*c));
        let value = quote.map_or(rest, |_| &rest[1..]);
        let end = value.find(|c: char| quote.map_or(c.is_whitespace() || c == '>', |quote| c == quote)).unwrap_or(value.len());
        attributes.push((name, &value[..end]));
        rest = &value[end..];
        if quote.is_some() {
            rest = rest.get(1..).unwrap_or_default();
        }
    }
}

/// Text from HTML in one line, not too long.
fn plain(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('&') {
        text.push_str(&rest[..start]);
        rest = &rest[start..];
        let entity = rest.find(';').filter(|end| *end < 10).map(|end| &rest[1..end]);
        let number = |entity: &str| match entity.strip_prefix('#')?.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok(),
            None => entity[1..].parse().ok(),
        };
        let c = entity.and_then(|entity| match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "oacute" => Some('ó'),
            _ => number(entity).and_then(char::from_u32),
        });
        text.push(c.unwrap_or('&'));
        rest = &rest[c.and(entity).map_or(1, |entity| entity.len() + 2)..];
    }
    text.push_str(rest);
    let words: Vec<&str> = text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()).collect();
    words.join(" ").chars().take(400).collect()
}
