//! Previews of links in the chat, as in the React client: images, videos, YouTube and web pages.
//! Finds out what a link is, downloads it and keeps the pictures that were shown last.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD as BASE64};
use iced::advanced::image::Handle;
use iced::Size;
use image::imageops::FilterType;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, RgbaImage};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue, CONTENT_TYPE, REFERER};
use crate::servers::Header;
use crate::tiles::Place;

use crate::film::{is_film, Film};
use reqwest::{redirect, Client, StatusCode, Url};

/// The largest preview in the chat.
pub const PREVIEW: Size = Size::new(448.0, 320.0);
/// The size of video previews.
pub const VIDEO: Size = Size::new(448.0, 252.0);
/// Largest image that is downloaded.
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// How much of a web page is read; the description is at its start.
const MAX_PAGE_BYTES: usize = 512 * 1024;
/// Largest image in memory while it is made smaller.
const MAX_DECODED_BYTES: u64 = 200 * 1024 * 1024;
/// Pictures out of sight that are kept in memory, most of them compressed; older ones are downloaded again when scrolled to.
const MAX_KEPT_BYTES: usize = 8 * 1024 * 1024;
/// Smaller pictures, like avatars, stay as they are.
const MIN_PACKED_BYTES: usize = 32 * 1024;
const CORNER: f32 = 8.0;
/// Describes public tweets, as X itself does not without an account.
const TWEETS: &str = "https://api.fxtwitter.com/status/";
const AVATARS: &str = "https://pbs.twimg.com/profile_images/";
pub const AVATAR: f32 = 40.0;
/// The side of the image on a file that is being attached.
pub const THUMBNAIL: f32 = 56.0;
const THUMBNAILS: &str = "https://img.youtube.com/vi/";
/// Same as in the Tauri client; some sites refuse unknown programs.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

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
fn original(url: &Url) -> Option<Url> {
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

#[derive(Debug, Clone)]
pub struct Picture {
    pub handle: Handle,
    /// On the screen, before scaling to the space there is.
    pub size: Size,
    bytes: usize,
    packed: Option<Packed>,
    /// Its frames, when it is an animated one.
    pub film: Option<Arc<Film>>,
}

/// A compressed preview, some 20 times smaller, from which the picture is made again without the network.
/// Of an animated one it is the whole file.
#[derive(Debug, Clone)]
pub struct Packed {
    file: Arc<[u8]>,
    size: Size,
    pixels: (u32, u32),
    corner: f32,
}

impl Packed {
    fn new(pixels: &RgbaImage, size: Size, corner: f32) -> Option<Self> {
        let mut file = Cursor::new(Vec::new());
        if pixels.pixels().all(|pixel| pixel.0[3] == 255) {
            let plain = DynamicImage::ImageRgba8(pixels.clone()).into_rgb8();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut file, 90).encode_image(&plain).ok()?;
        } else {
            // JPEG has no transparency.
            pixels.write_to(&mut file, ImageFormat::WebP).ok()?;
        }
        Some(Self { file: file.into_inner().into(), size, pixels: pixels.dimensions(), corner })
    }

    fn unpack(self) -> Option<Picture> {
        let mut image = open(&self.file)?;
        let (width, height) = self.pixels;
        if image.width() != width {
            image = image.thumbnail_exact(width, height);
        }
        Some(Picture::new(image.into_rgba8(), self.size, self.corner, Some(self)))
    }
}

impl Picture {
    fn new(mut pixels: RgbaImage, size: Size, corner: f32, packed: Option<Packed>) -> Self {
        round_corners(&mut pixels, corner);
        let (width, height) = pixels.dimensions();
        let bytes = pixels.into_raw();
        let film = packed.as_ref().filter(|packed| is_film(&packed.file)).map(|packed| Arc::new(Film::new(packed.file.clone(), packed.pixels, corner)));
        Self { size, bytes: bytes.len(), handle: Handle::from_rgba(width, height, bytes), packed, film }
    }
}

/// How to get a preview that came into view.
pub enum Source {
    Kept(Packed),
    Network,
}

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

/// What was found behind a link.
#[derive(Debug, Clone)]
pub enum Content {
    Picture(Picture),
    Video,
    Page(Page),
    Tweet(Box<Tweet>),
    Nothing,
}

pub enum State {
    Loading,
    Ready(Content),
    /// Out of sight and reduced to save memory; its place stays the same.
    Dropped(Size, Option<Packed>),
}

/// The previews, by the address they come from.
#[derive(Default)]
pub struct Media {
    entries: HashMap<String, (State, u64)>,
    /// Images folded by the user.
    pub folded: HashSet<String>,
    clock: u64,
    /// What is in or near the visible part of the conversations on screen.
    near: HashSet<String>,
    /// The conversations on screen.
    chats: Vec<Place>,
    /// Grows when those change. Previews in the tiles that stay report again when it does.
    pub turn: u64,
}

impl Media {
    pub fn get(&self, url: &str) -> Option<&State> {
        self.entries.get(url).map(|(state, _)| state)
    }

    /// Whether the preview takes the place of the link.
    pub fn replaces(&self, url: &str) -> bool {
        match self.get(url) {
            Some(State::Ready(content)) => matches!(content, Content::Picture(_) | Content::Video),
            Some(State::Dropped(..)) => true,
            _ => matches!(kind(url), Kind::Image | Kind::Video),
        }
    }

    /// The preview came close to the visible part. Returns where to get it from, unless it is there or on its way.
    pub fn show(&mut self, url: &str) -> Option<Source> {
        self.clock += 1;
        self.near.insert(url.to_string());
        if let Some((state, used)) = self.entries.get_mut(url) {
            *used = self.clock;
            match state {
                // It keeps its place in the meantime.
                State::Dropped(_, Some(packed)) => return Some(Source::Kept(packed.clone())),
                State::Dropped(_, None) => {}
                _ => return None,
            }
        }
        self.entries.insert(url.to_string(), (State::Loading, self.clock));
        Some(Source::Network)
    }

    pub fn loaded(&mut self, url: String, content: Content) {
        self.clock += 1;
        self.entries.insert(url, (State::Ready(content), self.clock));
        self.reduce();
    }

    /// The preview went far out of the visible part.
    pub fn hide(&mut self, url: &str) {
        if self.near.remove(url) {
            self.reduce();
        }
    }

    /// Nothing tells what goes out of sight together with the whole conversation.
    pub fn opened(&mut self, chats: Vec<Place>) {
        if self.chats != chats {
            self.chats = chats;
            self.near.clear();
            if self.chats.len() > 1 {
                // Nothing is freed before the others have reported.
                self.turn += 1;
            } else {
                self.reduce();
            }
        }
    }

    /// Frees the pixels of everything out of sight, and what was seen the longest ago completely.
    fn reduce(&mut self) {
        let is_picture = |state: &State| matches!(state, State::Ready(Content::Picture(_)) | State::Dropped(_, Some(_)));
        let mut far: Vec<_> = self.entries.iter_mut().filter(|(url, (state, _))| is_picture(state) && !self.near.contains(*url)).map(|(_, entry)| entry).collect();
        far.sort_by_key(|(_, used)| std::cmp::Reverse(*used));
        let mut kept = 0;
        for (state, _) in far {
            if let State::Ready(Content::Picture(picture)) = state {
                if picture.bytes < MIN_PACKED_BYTES && picture.film.is_none() {
                    kept += picture.bytes;
                    if kept > MAX_KEPT_BYTES {
                        *state = State::Dropped(picture.size, None);
                    }
                    continue;
                }
                *state = State::Dropped(picture.size, picture.packed.take());
            }
            if let State::Dropped(_, packed) = state {
                kept += packed.as_ref().map_or(0, |packed| packed.file.len());
                if kept > MAX_KEPT_BYTES {
                    *packed = None;
                }
            }
        }
    }

    /// After the network is back, what failed may work.
    pub fn retry(&mut self) {
        self.entries.retain(|_, (state, _)| !matches!(state, State::Ready(Content::Nothing)));
    }
}

/// Loopback, private and similar addresses: links in the chat must not reach into the local network.
fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let shared = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast() || ip.octets()[0] == 0 || shared
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            let special = first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 || ip.is_multicast();
            ip.is_loopback() || ip.is_unspecified() || special || ip.to_ipv4_mapped().is_some_and(|ip| is_local(ip.into()))
        }
    }
}

/// Addresses written as numbers never get to `Public`, so they are checked here.
fn is_allowed(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_matches(['[', ']']);
    matches!(url.scheme(), "http" | "https") && !host.parse().is_ok_and(is_local)
}

/// Finds only public addresses. The connection uses the very address checked here.
struct Public;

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

/// Sent to the addresses the user chose.
static HEADERS: RwLock<Vec<Header>> = RwLock::new(Vec::new());

pub fn use_headers(headers: &[Header]) {
    *HEADERS.write().unwrap_or_else(|error| error.into_inner()) = headers.to_vec();
}

/// The headers for an address: the same server, and the same folder or one inside of it.
fn headers_for(url: &Url, headers: &[Header]) -> HeaderMap {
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

async fn load_with(client: &Client, headers: HeaderMap, url: String, max: Size, scale: f32) -> Content {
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
        Ok(Found::Page(_, bytes)) if url.starts_with(TWEETS) => tweet(&bytes).map_or(Content::Nothing, |tweet| Content::Tweet(Box::new(tweet))),
        Ok(Found::Page(address, bytes)) => describe(&address, &String::from_utf8_lossy(&bytes)).map_or(Content::Nothing, Content::Page),
        Err(_) => Content::Nothing,
    }
}

/// shortcut: animated PNGs show their first frame, let `film.rs` read them when they get common.
fn decode(bytes: &[u8], max: Size, scale: f32, corner: f32, is_thumbnail: bool, packs: bool, plays: bool) -> Option<Picture> {
    // One at a time, because a photo needs far more memory than its preview.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|error| error.into_inner());

    let mut image = open(bytes)?;
    if is_thumbnail {
        // The thumbnail has black bars above and below.
        let height = image.width() * 9 / 16;
        image = image.crop_imm(0, image.height().saturating_sub(height) / 2, image.width(), height);
    }
    let natural = Size::new(image.width() as f32, image.height() as f32);
    let shrink = (max.width / natural.width).min(max.height / natural.height).min(1.0);
    let size = Size::new((natural.width * shrink).round().max(1.0), (natural.height * shrink).round().max(1.0));
    let (width, height) = ((size.width * scale).round() as u32, (size.height * scale).round() as u32);
    if width < image.width() {
        image = image.thumbnail_exact(width, height.max(1));
    }
    let pixels = image.into_rgba8();
    let corner = corner * pixels.width() as f32 / size.width;
    let packed = if plays && is_film(bytes) {
        Some(Packed { file: bytes.into(), size, pixels: pixels.dimensions(), corner })
    } else if packs && pixels.len() >= MIN_PACKED_BYTES {
        Packed::new(&pixels, size, corner)
    } else {
        None
    };
    Some(Picture::new(pixels, size, corner, packed))
}

/// Reads an image the right way up, unless it is too large.
fn open(bytes: &[u8]) -> Option<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?.into_decoder().ok()?;
    if decoder.total_bytes() > MAX_DECODED_BYTES {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(image)
}

/// Turns an image file into the logo of a server: a small square PNG in base64, kept in its settings.
pub fn read_logo(path: &Path) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    logo_from(&std::fs::read(path).ok()?)
}

/// The same for an image that was already read.
pub fn logo_from(bytes: &[u8]) -> Option<String> {
    // Twice the largest size it is shown in, for scaled screens.
    let image = open(bytes)?.resize_to_fill(128, 128, FilterType::Lanczos3);
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, ImageFormat::Png).ok()?;
    Some(BASE64.encode(png.into_inner()))
}

/// A small square from an image file; None for other files.
pub fn thumbnail(bytes: &[u8]) -> Option<Picture> {
    let side = 2 * THUMBNAIL as u32;
    let pixels = open(bytes)?.resize_to_fill(side, side, FilterType::Triangle).into_rgba8();
    Some(Picture::new(pixels, Size::new(THUMBNAIL, THUMBNAIL), 2.0 * CORNER, None))
}

/// The logo from the settings of a server, ready to be shown.
pub fn logo(png: &str, size: f32, corner: f32) -> Option<Picture> {
    decode(&BASE64.decode(png).ok()?, Size::new(size, size), 2.0, corner, false, false, false)
}

/// Turns an image file into the picture shown to other Lunas: a `data:` address of at most `max` characters.
pub fn read_face(path: &Path, max: usize) -> Option<String> {
    if std::fs::metadata(path).ok()?.len() > MAX_IMAGE_BYTES as u64 {
        return None;
    }
    let file = std::fs::read(path).ok()?;
    let address = |format: &str, bytes: &[u8]| format!("data:image/{format};base64,{}", BASE64.encode(bytes));
    // Four characters for every three bytes, after the start of the address.
    if let Some(gif) = crate::face::animated(&file, max.saturating_sub(address("gif", &[]).len()) / 4 * 3) {
        return Some(address("gif", &gif));
    }
    let image = open(&file)?.resize_to_fill(64, 64, FilterType::Lanczos3);
    let mut webp = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.to_rgba8()).write_to(&mut webp, ImageFormat::WebP).ok()?;
    let webp = address("webp", webp.get_ref());
    if webp.len() <= max {
        return Some(webp);
    }
    // JPEG has no transparency, so what is behind it becomes white.
    let mut plain = RgbaImage::from_pixel(64, 64, image::Rgba([255; 4]));
    image::imageops::overlay(&mut plain, &image.to_rgba8(), 0, 0);
    let plain = DynamicImage::ImageRgba8(plain).into_rgb8();
    [90, 80, 65, 50, 35, 20].into_iter().find_map(|quality| {
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality).encode_image(&plain).ok()?;
        Some(address("jpeg", &jpeg)).filter(|face| face.len() <= max)
    })
}

/// A picture that a Luna sent, round and ready to be shown.
pub fn face(address: &str) -> Option<Picture> {
    let (_, data) = address.strip_prefix("data:image/")?.split_once(";base64,")?;
    let mut face = decode(&BASE64.decode(data).ok()?, Size::new(64.0, 64.0), 2.0, 32.0, false, false, true)?;
    // Moving ones have half the pixels, but are shown as large as the others.
    face.size = Size::new(64.0, 64.0);
    if let Some(film) = face.film.as_mut().and_then(Arc::get_mut) {
        film.slow_down();
    }
    Some(face)
}

pub fn round_corners(image: &mut RgbaImage, radius: f32) {
    let (width, height) = (image.width() as f32, image.height() as f32);
    let radius = radius.min(width / 2.0).min(height / 2.0);
    let edge = radius.ceil() as u32;
    let (columns, rows) = image.dimensions();
    for y in (0..edge.min(rows)).chain(rows.saturating_sub(edge)..rows) {
        for x in (0..edge.min(columns)).chain(columns.saturating_sub(edge)..columns) {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let outside = |at: f32, length: f32| (radius - at).max(at - (length - radius)).max(0.0);
            let cover = (radius + 0.5 - outside(px, width).hypot(outside(py, height))).clamp(0.0, 1.0);
            let alpha = &mut image.get_pixel_mut(x, y).0[3];
            // A narrow image visits a pixel twice, so the result must not depend on the order.
            *alpha = (*alpha).min((255.0 * cover) as u8);
        }
    }
}

fn tweet(json: &[u8]) -> Option<Tweet> {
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
fn describe(address: &Url, html: &str) -> Option<Page> {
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

/// Saves the original image in a folder under its own name and returns where.
pub async fn save(url: String, folder: PathBuf) -> Result<PathBuf, String> {
    let address = Url::parse(&url).map_err(|error| error.to_string())?;
    let (client, headers) = access(&address).ok_or("not a public address")?;
    let Found::Image(bytes) = download(&client, headers, address.as_str()).await? else { return Err("not an image".into()) };
    save_as(&folder, &file_name(&url), &bytes)
}

fn save_as(folder: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_goes_only_to_the_server_and_folder_it_is_for() {
        let header = |url: &str| Header { url: url.into(), name: "X-Key".into(), value: "secret".into() };
        let headers = [header("https://img.example/private"), header("oops"), header("")];
        let sent = |url: &str| headers_for(&Url::parse(url).unwrap(), &headers).len();
        for url in ["https://img.example/private", "https://img.example/private/a.png", "https://img.example:443/private/a?b"] {
            assert_eq!(sent(url), 1, "{url}");
        }
        for url in [
            "http://img.example/private/a.png",
            "https://img.example:8443/private/a.png",
            "https://img.example.evil.com/private/a.png",
            "https://img.example@evil.com/private/a.png",
            "https://img.example/private2/a.png",
            "https://img.example/private/../a.png",
        ] {
            assert_eq!(sent(url), 0, "{url}");
        }
        let whole = [header("https://img.example/"), Header { value: " ".into(), ..header("https://img.example/") }];
        assert_eq!(headers_for(&Url::parse("https://img.example/a.png").unwrap(), &whole).len(), 1);
    }
    use std::io::{Read, Write};

    #[test]
    fn links_are_recognised_by_their_address() {
        let thumbnail = Kind::YouTube("https://img.youtube.com/vi/dQw4w9WgXcQ/hqdefault.jpg".into());
        for link in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&t=4s",
            "https://m.youtube.com/watch?list=x&v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?si=x",
            "https://youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/embed/dQw4w9WgXcQ",
        ] {
            assert_eq!(kind(link), thumbnail, "{link}");
        }
        assert_eq!(kind("https://a.pl/x.JPG?w=1#y"), Kind::Image);
        assert_eq!(kind("https://pbs.twimg.com/media/x?format=jpg&name=large"), Kind::Image);
        assert_eq!(kind("https://a.pl/film.webm"), Kind::Video);
        for link in ["https://a.pl", "https://a.png/", "https://youtube.com/watch?v=../../x", "https://evil.pl/watch?v=dQw4w9WgXcQ", "x"] {
            assert_eq!(kind(link), Kind::Unknown, "{link}");
        }
        for link in [
            "https://x.com/SpaceX/status/1732824684683784516?s=20",
            "https://mobile.twitter.com/SpaceX/status/1732824684683784516/photo/1",
            "https://nitter.net/SpaceX/status/1732824684683784516#m",
            "https://nitter.poast.org/SpaceX/status/1732824684683784516",
            "https://xcancel.com/i/web/status/1732824684683784516",
        ] {
            assert_eq!(kind(link), Kind::Tweet("https://api.fxtwitter.com/status/1732824684683784516".into()), "{link}");
        }
        for link in ["https://x.com/SpaceX", "https://x.com/a/status/12x", "https://evil.pl/a/status/12", "https://x.com/a/b/status/12"] {
            assert_eq!(kind(link), Kind::Unknown, "{link}");
        }
        let picture = |link| original(&Url::parse(link).unwrap()).map(String::from);
        let expected = Some("https://pbs.twimg.com/media/Ab-c.jpg?name=orig".to_string());
        assert_eq!(picture("https://nitter.net/pic/orig/media%2FAb-c.jpg"), expected);
        assert_eq!(picture("https://nitter.net/pic/media%2FAb-c.jpg%3Fname%3Dsmall"), expected);
        assert_eq!(picture("https://a.pl/pic/kot.jpg"), None);
        assert_eq!(file_name("https://a.pl/b/c.png?x"), "c.png");
        assert_eq!(file_name("https://a.pl/"), "a.pl");
    }

    #[test]
    fn local_addresses_are_refused() {
        let allowed = |url: &str| is_allowed(&Url::parse(url).unwrap());
        for url in ["http://127.0.0.1/a.png", "http://2130706433/", "http://[::1]/", "http://192.168.1.1/", "http://[::ffff:10.0.0.1]/", "http://100.64.0.1/", "http://0.0.0.0/", "file:///c:/a.png"] {
            assert!(!allowed(url), "{url}");
        }
        assert!(allowed("https://1.1.1.1/a.png") && allowed("https://a.pl/a.png"));
        let content = runtime().block_on(load("http://localhost:1/a.png".into(), PREVIEW, 1.0));
        assert!(matches!(content, Content::Nothing));
        let resolved = runtime().block_on(Public.resolve("localhost".parse().unwrap()));
        assert!(resolved.is_err(), "names are checked too");
    }

    #[test]
    fn pages_describe_themselves() {
        let html = r#"<html><head><TITLE>Za&#380;&oacute;&#x142;&amp;</title><meta charset=utf-8>
            <meta property="og:title" content="Tytu&#322; &quot;a > b&quot;"/><meta content='Opis
            strony' name=description><meta property=og:image content=/a.png><meta property="og:title" content="drugi">"#;
        let url = Url::parse("https://www.a.pl/b/c").unwrap();
        let page = describe(&url, html).unwrap();
        let expected = Page { site: "a.pl".into(), title: "Tytuł \"a > b\"".into(), description: "Opis strony".into(), image: Some("https://a.pl/a.png".replace("//a", "//www.a")) };
        assert_eq!(page, expected);
        assert_eq!(describe(&url, "<title>Sam ż</title>").unwrap().title, "Sam ż");
        assert_eq!(describe(&url, "<meta property=og:image content='http://127.0.0.1/a.png'>"), None);
        for broken in ["", "<meta", "<meta content=\"", "<meta a=", "<title", "<title>x", "<meta name='ż' content='&"] {
            assert_eq!(describe(&url, broken), None, "{broken}");
        }
    }

    #[test]
    fn tweets_are_read() {
        let json = r#"{"tweet":{"text":"Cześć","author":{"name":"Ala","screen_name":"ala","avatar_url":"https://a/a.jpg"},"likes":5,"replies":2,
            "created_timestamp":1701972573,"media":{"photos":[{"url":"https://a/1.jpg"}],"mosaic":{"formats":{"jpeg":"https://a/m.jpg"}}}}}"#;
        let read = tweet(json.as_bytes()).unwrap();
        assert_eq!((read.handle.as_str(), read.image.as_deref(), read.is_video, read.likes), ("ala", Some("https://a/m.jpg"), false, 5));
        let film = json.replace("\"photos\"", "\"videos\":[{\"thumbnail_url\":\"https://a/v.jpg\"}],\"photos\"");
        assert!(tweet(film.as_bytes()).is_some_and(|read| read.is_video && read.image.as_deref() == Some("https://a/v.jpg")));
        assert_eq!(tweet(b"<!DOCTYPE html>"), None);
        assert_eq!(tweet(br#"{"code":404,"message":"NOT_FOUND","tweet":null}"#), None);
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        let image = RgbaImage::from_pixel(width, height, image::Rgba([200, 0, 0, 255]));
        image.write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap()
    }

    #[test]
    fn downloads_are_told_apart_by_their_content() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let root = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut stream in server.incoming().flatten() {
                let mut request = [0; 2048];
                let length = stream.read(&mut request).unwrap_or_default();
                let request = String::from_utf8_lossy(&request[..length]).to_lowercase();
                let path = request.split(' ').nth(1).unwrap_or_default();
                let (status, kind, body) = match path {
                    "/plain" => ("200 OK", "image/png", png(1000, 500)),
                    "/guarded" if !request.contains("referer") => ("403 Forbidden", "text/html", Vec::new()),
                    "/guarded" => ("200 OK", "image/png", png(10, 10)),
                    "/film" => ("200 OK", "video/mp4", Vec::new()),
                    "/page.png" => ("200 OK", "text/html; charset=utf-8", b"<title>Strona</title>".to_vec()),
                    "/large" => ("200 OK", "image/png", vec![0; MAX_IMAGE_BYTES + 1]),
                    "/broken" => ("200 OK", "image/png", b"\x89PNG\r\n\x1a\nxxxx".to_vec()),
                    _ => ("404 Not Found", "image/png", png(10, 10)),
                };
                let head = format!("HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body));
            }
        });
        let client = Client::builder().no_proxy().build().unwrap();
        let runtime = runtime();
        let get = |path: &str| runtime.block_on(load_with(&client, HeaderMap::new(), format!("{root}{path}"), PREVIEW, 1.5));
        let Content::Picture(picture) = get("/plain") else { panic!("not a picture") };
        assert_eq!((picture.size, picture.bytes), (Size::new(448.0, 224.0), 672 * 336 * 4), "small, but sharp on this screen");
        assert!(matches!(get("/guarded"), Content::Picture(picture) if picture.size == Size::new(10.0, 10.0)));
        assert!(matches!(get("/film"), Content::Video));
        assert!(matches!(get("/page.png"), Content::Page(page) if page.title == "Strona"));
        for path in ["/large", "/broken", "/missing"] {
            assert!(matches!(get(path), Content::Nothing), "{path}");
        }
    }

    #[test]
    fn pictures_out_of_sight_make_room_and_failures_are_tried_again() {
        let mut media = Media::default();
        let packed = |megabytes: usize| Packed { file: vec![0; megabytes * 1024 * 1024].into(), size: PREVIEW, pixels: (1, 1), corner: 0.0 };
        let picture = |megabytes| Content::Picture(Picture { handle: Handle::from_rgba(1, 1, vec![0; 4]), size: PREVIEW, bytes: MIN_PACKED_BYTES, packed: Some(packed(megabytes)), film: None });
        media.opened(vec![("s".into(), "#a".into())]);
        for name in ["a", "b", "c"] {
            assert!(matches!(media.show(name), Some(Source::Network)));
            assert!(media.show(name).is_none(), "already loading");
            media.loaded(name.into(), picture(3));
        }
        assert!(["a", "b", "c"].iter().all(|name| matches!(media.get(name), Some(State::Ready(_)))), "all are visible");
        media.hide("b");
        assert!(matches!(media.get("b"), Some(State::Dropped(size, Some(_))) if *size == PREVIEW) && media.replaces("b"));
        assert!(matches!(media.show("b"), Some(Source::Kept(_))), "without the network");
        media.hide("b");
        media.loaded("b".into(), picture(3));
        assert!(matches!(media.get("b"), Some(State::Dropped(..))), "out of sight again before it was ready");
        media.opened(vec![("s".into(), "#a".into())]);
        assert!(matches!(media.get("a"), Some(State::Ready(_))), "still the same conversation");
        media.opened(vec![("s".into(), "#b".into())]);
        assert!(matches!(media.get("c"), Some(State::Dropped(_, Some(_)))));
        assert!(matches!(media.get("a"), Some(State::Dropped(_, None))), "seen the longest ago");
        assert!(matches!(media.show("a"), Some(Source::Network)));

        let link = "https://a.pl/x.png";
        assert!(media.replaces(link), "an image, judging by the address");
        media.show(link);
        media.loaded(link.into(), Content::Nothing);
        assert!(!media.replaces(link), "the link comes back when there is no image");
        media.retry();
        assert!(media.show(link).is_some());
    }

    #[test]
    fn a_picture_looks_the_same_after_it_was_out_of_sight() {
        for alpha in [255, 100] {
            let photo = RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, y as u8 * 2, 90, alpha]));
            let mut file = Cursor::new(Vec::new());
            photo.write_to(&mut file, ImageFormat::Png).unwrap();
            let before = decode(file.get_ref(), PREVIEW, 1.0, CORNER, false, true, true).unwrap();
            let after = before.packed.clone().unwrap().unpack().unwrap();
            assert_eq!((after.size, after.bytes), (before.size, before.bytes));
            assert!(after.packed.is_some_and(|packed| packed.file.len() * 5 < before.bytes), "much smaller");
            let pixels = |picture: &Picture| match &picture.handle {
                Handle::Rgba { pixels, .. } => pixels.clone(),
                _ => panic!("not pixels"),
            };
            let (before, after) = (pixels(&before), pixels(&Picture { packed: None, ..after }));
            assert!(before.iter().zip(after.iter()).all(|(a, b)| a.abs_diff(*b) < 12));
        }
    }

    #[test]
    fn an_animated_picture_plays_again_after_it_was_out_of_sight() {
        use crate::film::tests::gif;
        use image::codecs::gif::Repeat;
        let frames = [([255, 0, 0], 50), ([0, 0, 255], 50)];
        // The small one needs little memory, but its thread has to end too.
        for (side, shown) in [(640, 320.0), (20, 20.0)] {
            let file = gif(side, side, Repeat::Infinite, &frames);
            let picture = decode(&file, PREVIEW, 1.5, CORNER, false, true, true).unwrap();
            assert!(picture.film.is_some() && picture.size == Size::new(shown, shown));
            let bytes = picture.bytes;
            let mut media = Media::default();
            media.show("a");
            media.loaded("a".into(), Content::Picture(picture));
            media.hide("a");
            let Some(Source::Kept(packed)) = media.show("a") else { panic!("not kept") };
            let again = packed.unpack().unwrap();
            assert!(again.film.is_some() && (again.size, again.bytes) == (Size::new(shown, shown), bytes));
            assert!(decode(&file, PREVIEW, 1.5, CORNER, false, false, false).unwrap().film.is_none(), "logos stay still");
        }
    }

    #[test]
    fn saved_images_get_a_safe_name_and_overwrite_nothing() {
        let folder = std::env::temp_dir().join(format!("luna-media-{}", crate::servers::new_id()));
        std::fs::create_dir_all(&folder).unwrap();
        let save = |name: &str| save_as(&folder, name, &png(1, 1)).map(|path| path.file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(save("kot.exe").unwrap(), "Luna-kot.png");
        assert_eq!(save("kot.exe").unwrap(), "Luna-kot (2).png");
        assert_eq!(save("..\\..\\a:b.png").unwrap(), "Luna-______a_b.png");
        assert!(save_as(&folder, "a.png", b"MZ not an image").is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_face_fits_into_the_messages_and_opens_again() {
        let file = std::env::temp_dir().join(format!("luna-face-{}.png", crate::servers::new_id()));
        // Noise is the hardest to make small.
        let mut seed = 1u32;
        let noise = RgbaImage::from_fn(200, 120, |_, _| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            image::Rgba([(seed >> 8) as u8, (seed >> 16) as u8, (seed >> 24) as u8, 255])
        });
        noise.save(&file).unwrap();
        let made = read_face(&file, crate::luna::MAX_FACE).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(made.len() <= crate::luna::MAX_FACE && made.starts_with("data:image/jpeg;base64,"));
        assert_eq!(face(&made).unwrap().size, Size::new(64.0, 64.0));
        assert!(face(&made).unwrap().film.is_none());
        let frames: Vec<_> = (0..20).map(|n| ([n * 12, 0, 255 - n * 12], 50)).collect();
        std::fs::write(&file, crate::film::tests::gif(200, 120, image::codecs::gif::Repeat::Infinite, &frames)).unwrap();
        let made = read_face(&file, crate::luna::MAX_FACE).unwrap();
        std::fs::remove_file(&file).unwrap();
        assert!(made.len() <= crate::luna::MAX_FACE && made.starts_with("data:image/gif;base64,"));
        assert!(face(&made).is_some_and(|face| face.film.is_some() && face.size == Size::new(64.0, 64.0)), "it moves");
        assert!(face("data:image/png;base64,AAAA").is_none() && face("https://x/y.png").is_none());
    }

    #[test]
    fn a_logo_becomes_a_small_square() {
        let file = std::env::temp_dir().join(format!("luna-logo-{}.png", crate::servers::new_id()));
        RgbaImage::from_pixel(300, 200, image::Rgba([255, 0, 0, 255])).save(&file).unwrap();
        let png = read_logo(&file).unwrap();
        assert_eq!(open(&BASE64.decode(&png).unwrap()).unwrap().to_rgba8().dimensions(), (128, 128));
        assert_eq!(logo(&png, 48.0, 24.0).unwrap().size, Size::new(48.0, 48.0));
        std::fs::write(&file, "not an image").unwrap();
        assert!(read_logo(&file).is_none());
        std::fs::remove_file(file).unwrap();
    }
}
