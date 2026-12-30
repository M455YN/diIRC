//! Downloads what a link leads to, but never from this computer or the local network unless the user allowed it.

use crate::servers::Header;
use iced::Size;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE, REFERER};
use reqwest::{redirect, Client, StatusCode, Url};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::Duration;

use super::decode::decode;
use super::kind::{original, THUMBNAILS, TWEETS};
use super::page::{describe, tweet, AVATARS};
use super::*;

/// Largest image that is downloaded.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// How much of a web page is read; the description is at its start.
const MAX_PAGE_BYTES: usize = 512 * 1024;
/// Same as in the Tauri client; some sites refuse unknown programs.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
/// Sent to the addresses the user chose.
static HEADERS: RwLock<Vec<Header>> = RwLock::new(Vec::new());
pub fn use_headers(headers: &[Header]) {
    *HEADERS.write().unwrap_or_else(|error| error.into_inner()) = headers.to_vec();
}

/// The headers for an address: the same server, and the same folder or one inside of it.
pub fn headers_for(url: &Url, headers: &[Header]) -> HeaderMap {
    let fits = |header: &&Header| {
        let Ok(start) = Url::parse(header.url.trim()) else { return false };
        let path = url.path().strip_prefix(start.path());
        let is_inside = path.is_some_and(|rest| rest.is_empty() || rest.starts_with('/') || start.path().ends_with('/'));
        matches!(url.scheme(), "http" | "https") && url.origin() == start.origin() && is_inside
    };
    let pairs = headers.iter().filter(fits).filter_map(|header| {
        let mut value = HeaderValue::from_str(header.value.trim()).ok().filter(|value| !value.is_empty())?;
        value.set_sensitive(true);
        Some((HeaderName::from_bytes(header.name.trim().as_bytes()).ok()?, value))
    });
    pairs.collect()
}

/// How to get an address, or None when it is a forbidden one. Servers with a header may be local ones,
/// as the user entered them, but they cannot pass the header on to another server.
fn access(url: &Url) -> Option<(Client, HeaderMap)> {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    let headers = headers_for(url, &HEADERS.read().unwrap_or_else(|error| error.into_inner()));
    if headers.is_empty() {
        return is_allowed(url).then(|| (client(), headers));
    }
    let build = || {
        let redirects = redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 5 || attempt.previous()[0].origin() != attempt.url().origin() {
                attempt.error("a forbidden redirect")
            } else {
                attempt.follow()
            }
        });
        Client::builder().user_agent(USER_AGENT).timeout(Duration::from_secs(15)).redirect(redirects).build().expect("a valid HTTP client")
    };
    Some((CLIENT.get_or_init(build).clone(), headers))
}

/// Loopback, private and similar addresses: links in the chat must not reach into the local network.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
            ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_multicast()
                || ip.is_broadcast()
                || ip.octets()[0] == 0
                || shared
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            let special = first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 || ip.is_multicast();
            ip.is_loopback() || ip.is_unspecified() || special || ip.to_ipv4_mapped().is_some_and(|ip| is_local(ip.into()))
        }
    }
}

/// Addresses written as numbers never get to `Public`, so they are checked here.
pub fn is_allowed(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    matches!(url.scheme(), "http" | "https") && !host.parse().is_ok_and(is_local)
}

/// Finds only public addresses. The connection uses the very address checked here.
pub struct Public;
impl Resolve for Public {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<SocketAddr> = tokio::net::lookup_host((name.as_str(), 0)).await?.collect();
            if found.iter().any(|address| is_local(address.ip())) {
                return Err("a local address".into());
            }
            Ok(Box::new(found.into_iter()) as Addrs)
        })
    }
}

fn client() -> Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    let build = || {
        let redirects = redirect::Policy::custom(|attempt| {
            if attempt.previous().len() > 5 || !is_allowed(attempt.url()) {
                attempt.error("a forbidden redirect")
            } else {
                attempt.follow()
            }
        });
        let builder = Client::builder().user_agent(USER_AGENT).timeout(Duration::from_secs(15)).redirect(redirects);
        builder.dns_resolver(Arc::new(Public)).build().expect("a valid HTTP client")
    };
    CLIENT.get_or_init(build).clone()
}

enum Found {
    Image(Vec<u8>),
    Video,
    /// With its final address, for relative links.
    Page(Url, Vec<u8>),
}

async fn download(client: &Client, headers: HeaderMap, url: &str) -> Result<Found, String> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
    let _slot = SLOTS.acquire().await.map_err(|error| error.to_string())?;
    let mut request = client.get(url).headers(headers);
    let mut response = request.try_clone().ok_or("not repeatable")?.send().await.map_err(|error| error.to_string())?;
    if response.status() == StatusCode::FORBIDDEN {
        // The Tauri client gets past protection against embedding the same way.
        request = request.header(REFERER, "https://boards.4chan.org/");
        response = request.send().await.map_err(|error| error.to_string())?;
    }
    if !response.status().is_success() {
        return Err(response.status().to_string());
    }
    let kind = response.headers().get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or("image/jpeg").to_ascii_lowercase();
    let is_page = kind.starts_with("text/html") || url.starts_with(TWEETS);
    if kind.starts_with("video/") {
        return Ok(Found::Video);
    }
    if !is_page && !kind.starts_with("image/") && !kind.starts_with("application/octet-stream") {
        return Err(kind);
    }
    let address = response.url().clone();
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        bytes.extend_from_slice(&chunk);
        if is_page && bytes.len() >= MAX_PAGE_BYTES {
            break;
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err("the image is too large".into());
        }
    }
    Ok(if is_page { Found::Page(address, bytes) } else { Found::Image(bytes) })
}

/// Finds out what is behind a link. Pictures are made to fit `max`, for a screen with this scale.
pub async fn load(url: String, max: Size, scale: f32) -> Content {
    let Ok(address) = Url::parse(&url).map(|address| original(&address).unwrap_or(address)) else { return Content::Nothing };
    match access(&address) {
        Some((client, headers)) => load_with(&client, headers, address.into(), max, scale).await,
        None => Content::Nothing,
    }
}

/// Makes a picture again that was out of sight.
pub async fn unpack(packed: Packed) -> Content {
    let picture = tokio::task::spawn_blocking(move || packed.unpack()).await;
    picture.ok().flatten().map_or(Content::Nothing, Content::Picture)
}

pub async fn load_with(client: &Client, headers: HeaderMap, url: String, max: Size, scale: f32) -> Content {
    match download(client, headers, &url).await {
        Ok(Found::Image(bytes)) => {
            let is_thumbnail = url.starts_with(THUMBNAILS);
            // Larger ones are for the viewer, which forgets them.
            let packs = max == PREVIEW;
            let (max, corner) = if url.starts_with(AVATARS) { (Size::new(AVATAR, AVATAR), AVATAR / 2.0) } else { (max, CORNER) };
            let decoded = tokio::task::spawn_blocking(move || decode(&bytes, max, scale, corner, is_thumbnail, packs, true)).await;
            decoded.ok().flatten().map_or(Content::Nothing, Content::Picture)
        }
        Ok(Found::Video) => Content::Video,
        Ok(Found::Page(_, bytes)) if url.starts_with(TWEETS) => {
            tweet(&bytes).map_or(Content::Nothing, |tweet| Content::Tweet(Box::new(tweet)))
        }
        Ok(Found::Page(address, bytes)) => describe(&address, &String::from_utf8_lossy(&bytes)).map_or(Content::Nothing, Content::Page),
        Err(_) => Content::Nothing,
    }
}

/// Saves the original image in a folder under its own name and returns where.
pub async fn save(url: String, folder: PathBuf) -> Result<PathBuf, String> {
    let address = Url::parse(&url).map_err(|error| error.to_string())?;
    let (client, headers) = access(&address).ok_or("not a public address")?;
    let Found::Image(bytes) = download(&client, headers, address.as_str()).await? else { return Err("not an image".into()) };
    save_as(&folder, &file_name(&url), &bytes)
}

pub fn save_as(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    // The ending comes from the content, so a link cannot save a program.
    let format = image::guess_format(bytes).map_err(|error| error.to_string())?;
    let ending = format.extensions_str().first().copied().unwrap_or("img");
    let name = name.rsplit_once('.').map_or(name, |(name, _)| name);
    let name: String = name.chars().map(|c| if c.is_alphanumeric() || "-_".contains(c) { c } else { '_' }).take(80).collect();
    for number in 1..1000 {
        // The prefix also keeps away from names reserved by Windows.
        let copy = if number == 1 { String::new() } else { format!(" ({number})") };
        let path = folder.join(format!("Luna-{name}{copy}.{ending}"));
        match std::fs::File::create_new(&path).and_then(|mut file| std::io::Write::write_all(&mut file, bytes)) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            result => return result.map(|()| path).map_err(|error| error.to_string()),
        }
    }
    Err("too many files with this name".into())
}
