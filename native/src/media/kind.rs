//! What a link leads to, judging only by its address.

use reqwest::Url;

pub const THUMBNAILS: &str = "https://img.youtube.com/vi/";
/// Describes public tweets, as X itself does not without an account.
pub const TWEETS: &str = "https://api.fxtwitter.com/status/";
/// What a link is, judging by its address.
#[derive(Debug, PartialEq)]
pub enum Kind {
    Image,
    Video,
    /// With the address of its thumbnail.
    YouTube(String),
    /// With the address of its description.
    Tweet(String),
    Unknown,
}

pub fn kind(link: &str) -> Kind {
    let Ok(url) = Url::parse(link) else { return Kind::Unknown };
    let host = url.host_str().unwrap_or_default();
    let host = host.strip_prefix("www.").or(host.strip_prefix("m.")).or(host.strip_prefix("music.")).unwrap_or(host);
    let mut path = url.path_segments().into_iter().flatten();
    let parameter = |name: &str| url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned());
    let video = match host {
        "youtu.be" => path.next().map(String::from),
        "youtube.com" | "youtube-nocookie.com" => match path.next() {
            Some("watch") => parameter("v"),
            Some("embed" | "v" | "shorts" | "live") => path.next().map(String::from),
            _ => None,
        },
        _ => None,
    };
    let is_id = |id: &String| id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if let Some(id) = video.filter(is_id) {
        return Kind::YouTube(format!("{THUMBNAILS}{id}/hqdefault.jpg"));
    }
    if let Some(id) = tweet_id(host, url.path()) {
        return Kind::Tweet(format!("{TWEETS}{id}"));
    }
    let last = url.path().rsplit('/').next().unwrap_or_default();
    let extension = last.rsplit_once('.').map(|(_, extension)| extension.to_string());
    for extension in [extension, parameter("format"), parameter("ext")].into_iter().flatten() {
        match extension.to_ascii_lowercase().as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" => return Kind::Image,
            "mp4" | "webm" | "mov" | "ogg" | "m4v" | "mkv" => return Kind::Video,
            _ => {}
        }
    }
    Kind::Unknown
}

/// The number of a tweet, from X, Nitter or another site that shows tweets.
/// Keep in step with `src/lib/tweet.ts`.
fn tweet_id<'a>(host: &str, path: &'a str) -> Option<&'a str> {
    let host = host.strip_prefix("mobile.").unwrap_or(host);
    let known = ["x.com", "twitter.com", "xcancel.com", "fxtwitter.com", "vxtwitter.com", "fixupx.com", "fixvx.com"];
    if !known.contains(&host) && !host.split('.').any(|part| part == "nitter") {
        return None;
    }
    let (user, rest) = path.strip_prefix('/')?.split_once("/status/")?;
    let id = rest.split('/').next()?;
    let is_user = user == "i/web" || !user.is_empty() && user.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    (is_user && !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Nitter is often behind a check for robots, so its pictures are taken from where they come from.
pub fn original(url: &Url) -> Option<Url> {
    let path = url.path().strip_prefix("/pic/")?.replace("%2F", "/").replace("%2f", "/").replace("%3F", "?").replace("%3f", "?");
    let path = path.strip_prefix("orig/").unwrap_or(&path).split('?').next()?;
    let folder = path.split_once('/')?.0;
    (folder == "media" || folder.ends_with("thumb")).then(|| Url::parse(&format!("https://pbs.twimg.com/{path}?name=orig")).ok())?
}

/// The last part of the address, or its host.
pub fn file_name(link: &str) -> String {
    let Ok(url) = Url::parse(link) else { return link.to_string() };
    let name = url.path().rsplit('/').next().filter(|name| !name.is_empty());
    name.or(url.host_str()).unwrap_or(link).to_string()
}
