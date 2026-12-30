use std::io::Cursor;

use base64::prelude::{Engine, BASE64_STANDARD as BASE64};
use iced::advanced::image::Handle;
use image::{ImageFormat, RgbaImage};
use reqwest::dns::Resolve;
use reqwest::header::HeaderMap;
use reqwest::{Client, Url};

use super::decode::*;
use super::download::*;
use super::kind::*;
use super::page::*;
use super::*;
use crate::servers::Header;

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
    for url in [
        "http://127.0.0.1/a.png",
        "http://2130706433/",
        "http://[::1]/",
        "http://192.168.1.1/",
        "http://[::ffff:10.0.0.1]/",
        "http://100.64.0.1/",
        "http://0.0.0.0/",
        "file:///c:/a.png",
    ] {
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
    let expected = Page {
        site: "a.pl".into(),
        title: "Tytuł \"a > b\"".into(),
        description: "Opis strony".into(),
        image: Some("https://a.pl/a.png".replace("//a", "//www.a")),
    };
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
    let picture = |megabytes| {
        Content::Picture(Picture {
            handle: Handle::from_rgba(1, 1, vec![0; 4]),
            size: PREVIEW,
            bytes: MIN_PACKED_BYTES,
            packed: Some(packed(megabytes)),
            film: None,
        })
    };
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
