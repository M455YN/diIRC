//! Attached files: taking them from the disk or the clipboard, and sending them to a public host. What goes to
//! the chat is only the address the host answers with. The hosts and their rules are those of the Tauri client.

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use reqwest::header::CONTENT_TYPE;
use reqwest::{Client, Url};

use crate::media;
use crate::media::Picture;
use crate::servers::{Host, Uploads};
use crate::view::t;

const LITTERBOX: &str = "https://litterbox.catbox.moe/resources/internals/api.php";
const POMF: &str = "https://pomf.cat/upload.php";
/// shortcut: a file is sent from memory; stream it to allow larger ones.
const MAX_BYTES: u64 = 200 * 1024 * 1024;
/// Only images up to this size are shown before they are sent.
const MAX_IMAGE_BYTES: u64 = 10 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum Source {
    File(PathBuf),
    /// A PNG from the clipboard.
    Image(Arc<Vec<u8>>),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::File(path) => path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(),
            Self::Image(_) => "image.png".into(),
        }
    }

    fn read(&self, max: u64) -> Result<Vec<u8>, String> {
        let path = match self {
            Self::File(path) => path,
            Self::Image(png) => return Ok(png.to_vec()),
        };
        let about = std::fs::metadata(path).map_err(|error| error.to_string())?;
        if !about.is_file() {
            return Err(t("only files can be sent", "można wysyłać tylko pliki").into());
        }
        if about.len() > max {
            return Err(format!("{} {} MB", t("the file is larger than", "plik jest większy niż"), max / 1024 / 1024));
        }
        std::fs::read(path).map_err(|error| error.to_string())
    }
}

/// Runs slow work away from the window.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work).await.ok()
}

/// The small image of a file, when it is an image.
pub async fn thumbnail(source: Source) -> Option<Picture> {
    apart(move || media::thumbnail(&source.read(MAX_IMAGE_BYTES).ok()?)).await?
}

/// Files or an image from the clipboard; nothing when it holds text, which the message field takes itself.
pub async fn from_clipboard() -> Vec<Source> {
    let read = || {
        let mut clipboard = arboard::Clipboard::new().ok()?;
        if let Some(files) = clipboard.get().file_list().ok().filter(|files| !files.is_empty()) {
            return Some(files.into_iter().map(Source::File).collect());
        }
        if clipboard.get_text().is_ok_and(|text| !text.is_empty()) {
            return None;
        }
        let image = clipboard.get_image().ok()?;
        let image = image::RgbaImage::from_raw(image.width as u32, image.height as u32, image.bytes.into_owned())?;
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(vec![Source::Image(Arc::new(png.into_inner()))])
    };
    apart(read).await.flatten().unwrap_or_default()
}

/// Sends a file to the host and returns its address.
pub async fn send(source: Source, uploads: Uploads) -> Result<String, String> {
    let name = source.name();
    let bytes = apart(move || source.read(MAX_BYTES)).await.ok_or("cancelled")??;
    match uploads.to {
        Host::Disabled => Err(t("sending files is turned off in the settings", "wysyłanie plików jest wyłączone w ustawieniach").into()),
        Host::Litterbox => {
            let time = format!("{}h", uploads.hours);
            let answer = post(LITTERBOX, &[("reqtype", "fileupload"), ("time", &time)], "fileToUpload", &name, bytes).await?;
            address(answer.trim()).ok_or_else(|| short(&answer))
        }
        Host::Pomf => {
            let server = pomf_server(&uploads.pomf).ok_or(t("wrong address of the Pomf server", "nieprawidłowy adres serwera Pomf"))?;
            let answer = post(server.as_str(), &[], "files[]", &name, bytes).await?;
            pomf_address(&server, &answer)
        }
    }
}

/// An address to show in the chat.
fn address(text: &str) -> Option<String> {
    let fits = crate::link::link_at(text) == Some(text) && text.len() < 400;
    fits.then(|| text.to_string())
}

/// The start of an unexpected answer, for a message about it.
fn short(answer: &str) -> String {
    // Web pages say nothing readable.
    if answer.trim_start().starts_with('<') {
        return t("the server did not give an address", "serwer nie podał adresu").into();
    }
    answer.chars().filter(|c| !c.is_control()).take(120).collect()
}

async fn post(url: &str, fields: &[(&str, &str)], file_field: &str, name: &str, bytes: Vec<u8>) -> Result<String, String> {
    let (kind, body) = form(fields, file_field, name, bytes);
    // Large files take long, so only silence ends the attempt.
    let client =
        Client::builder().user_agent("Mozilla/5.0").connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(120));
    let client = client.build().map_err(|error| error.to_string())?;
    let response = client.post(url).header(CONTENT_TYPE, kind).body(body).send().await.map_err(|error| error.without_url().to_string())?;
    let status = response.status();
    let answer = response.text().await.map_err(|error| error.without_url().to_string())?;
    if status.is_success() {
        Ok(answer)
    } else {
        Err(format!("{status} {}", short(&answer)))
    }
}

/// The content type and the body of a form with a file.
fn form(fields: &[(&str, &str)], file_field: &str, name: &str, bytes: Vec<u8>) -> (String, Vec<u8>) {
    let mut boundary = String::from("luna-form");
    while bytes.windows(boundary.len()).any(|part| part == boundary.as_bytes()) {
        boundary += &crate::servers::new_id();
    }
    let mut body = Vec::with_capacity(bytes.len() + 1024);
    for (field, value) in fields {
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n").into_bytes());
    }
    let name = name.replace(['"', '\\', '\r', '\n'], "_");
    let head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n");
    body.extend(head.into_bytes());
    body.extend(bytes);
    body.extend(format!("\r\n--{boundary}--\r\n").into_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// The full address of the script that takes files.
fn pomf_server(typed: &str) -> Option<Url> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Url::parse(POMF).ok();
    }
    let full = if typed.contains("://") { typed.to_string() } else { format!("https://{typed}") };
    let mut url = Url::parse(&full).ok().filter(|url| matches!(url.scheme(), "http" | "https"))?;
    if url.path() == "/" {
        url.set_path("/upload.php");
    }
    Some(url)
}

fn pomf_address(server: &Url, answer: &str) -> Result<String, String> {
    let json: serde_json::Value = serde_json::from_str(answer).map_err(|_| short(answer))?;
    let file = &json["files"][0];
    let found = ["url", "url_full", "name"].iter().find_map(|key| file[key].as_str().filter(|text| !text.is_empty()));
    let Some(found) = found.filter(|_| json["success"] != false) else {
        let reason = ["description", "error", "errorcode"].iter().find_map(|key| json[key].as_str());
        return Err(short(reason.unwrap_or(answer)));
    };
    let is_full = found.contains("://") || found.starts_with("//");
    let full = if !is_full && server.host_str() == Some("pomf.cat") {
        format!("https://a.pomf.cat/{}", found.trim_start_matches('/'))
    } else {
        // Relative addresses count from the root of the server.
        server.join("/").and_then(|root| root.join(found)).map_err(|error| error.to_string())?.into()
    };
    address(&full).ok_or_else(|| short(answer))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn pomf_answers_become_addresses() {
        let read = |server: &str, answer: &str| pomf_address(&pomf_server(server).unwrap(), answer);
        assert_eq!(read("", r#"{"success":true,"files":[{"url":"abc.png"}]}"#).unwrap(), "https://a.pomf.cat/abc.png");
        assert_eq!(read("moj.pl", r#"{"files":[{"name":"abc.png"}]}"#).unwrap(), "https://moj.pl/abc.png");
        assert_eq!(read("http://moj.pl:81/up", r#"{"files":[{"url":"//cdn.pl/a.png"}]}"#).unwrap(), "http://cdn.pl/a.png");
        assert_eq!(read("moj.pl", r#"{"files":[{"url":"https://cdn.pl/a.png"}]}"#).unwrap(), "https://cdn.pl/a.png");
        assert_eq!(read("", r#"{"success":false,"description":"za duży"}"#).unwrap_err(), "za duży");
        assert_eq!(read("", "za dużo").unwrap_err(), "za dużo");
        assert!(read("moj.pl", r#"{"files":[{"url":"javascript:alert(1)"}]}"#).is_err());
        assert!(pomf_server("ftp://moj.pl").is_none());
        assert_eq!(address("https://a.pl/x.png\r\nQUIT"), None);
    }

    #[test]
    fn a_file_reaches_the_host() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut got = Vec::new();
            let mut part = [0; 4096];
            while !got.ends_with(b"--\r\n") {
                let count = stream.read(&mut part).unwrap();
                got.extend(&part[..count]);
            }
            let body = r#"{"success":true,"files":[{"url":"k.png"}]}"#;
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            String::from_utf8_lossy(&got).into_owned()
        });
        let file = std::env::temp_dir().join(format!("zdjęcie-{}.png", crate::servers::new_id()));
        std::fs::write(&file, b"luna-form\0dane").unwrap();
        let uploads = Uploads { to: Host::Pomf, pomf: host.clone(), ..Uploads::default() };
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let sent = runtime.block_on(send(Source::File(file.clone()), uploads));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(sent, Ok(format!("{host}/k.png")));
        let got = server.join().unwrap();
        assert!(got.starts_with("POST /upload.php ") && got.contains("name=\"files[]\"; filename=\"zdjęcie-"), "{got}");
        assert!(got.contains("\r\n\r\nluna-form\0dane\r\n--luna-form"), "{got}");
    }
}
