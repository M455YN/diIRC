//! The store: a folder with extension files, on this computer, on a shared drive (`\\server\luna`) or on a web server that
//! lists its files (IIS with directory browsing, nginx with `autoindex`, ...).

use std::path::Path;

use reqwest::Url;
use semver::Version;

use super::net::{self, Problem, Request};
use super::{read_manifest, Manifest, MAX_SOURCE};
use crate::view::t;

const MAX_FILES: usize = 100;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub manifest: Manifest,
    pub source: String,
}

pub fn is_address(place: &str) -> bool {
    place.contains("://")
}

/// The extensions in the store, each once in its newest version. Other files are left out.
pub async fn browse(place: String, pin: Option<String>) -> Result<Vec<Found>, Problem> {
    let sources = if is_address(&place) {
        download(&place, pin).await?
    } else {
        // A server that is turned off can take a while to fail.
        tokio::task::spawn_blocking(move || read(Path::new(&place)))
            .await
            .map_err(|error| error.to_string())?
            .map_err(|error| error.to_string())?
    };
    let mut found: Vec<Found> =
        sources.into_iter().filter_map(|source| Some(Found { manifest: read_manifest(&source).ok()?, source })).collect();
    found.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id).then_with(|| version(&b.manifest).cmp(&version(&a.manifest))));
    found.dedup_by(|a, b| a.manifest.id == b.manifest.id);
    found.sort_by_key(|found| found.manifest.name.to_lowercase());
    Ok(found)
}

fn version(manifest: &Manifest) -> Option<Version> {
    Version::parse(&manifest.version).ok()
}

/// Whether the one in the store should replace the installed one.
pub fn is_newer(found: &Manifest, installed: &Manifest) -> bool {
    match (version(found), version(installed)) {
        (Some(found), Some(installed)) => found > installed,
        _ => found.version != installed.version,
    }
}

fn read(folder: &Path) -> std::io::Result<Vec<String>> {
    let mut sources = Vec::new();
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        let is_script = path.extension().is_some_and(|ending| ending.eq_ignore_ascii_case("js"));
        if is_script && std::fs::metadata(&path).is_ok_and(|file| file.is_file() && file.len() <= MAX_SOURCE as u64) {
            sources.extend(std::fs::read_to_string(&path));
        }
        if sources.len() >= MAX_FILES {
            break;
        }
    }
    Ok(sources)
}

async fn download(place: &str, pin: Option<String>) -> Result<Vec<String>, Problem> {
    let mut base = Url::parse(place).map_err(|error| error.to_string())?;
    let is_here = matches!(base.host_str(), Some("localhost" | "127.0.0.1"));
    // Anyone on the way could put another program in the place of an extension.
    if base.scheme() != "https" && !(base.scheme() == "http" && is_here) {
        return Err(t(
            "The address must start with https://. Without a certificate use a shared folder, such as \\\\server\\luna.",
            "Adres musi zaczynać się od https://. Bez certyfikatu użyj folderu udostępnionego, np. \\\\serwer\\luna.",
        )
        .to_string()
        .into());
    }
    base.set_query(None);
    base.set_fragment(None);
    if !base.path().ends_with('/') {
        base.set_path(&format!("{}/", base.path()));
    }
    let allowed = vec![net::host(base.as_str())];
    let get = |url: String| net::request(Request { url, ..Request::default() }, allowed.clone(), pin.clone());
    let list = get(base.to_string()).await?;
    if list.status != 200 {
        return Err(format!("{} {}", t("The server answered with", "Serwer odpowiedział kodem"), list.status).into());
    }
    let mut sources = Vec::new();
    for url in links(&base, &list.body) {
        let file = get(url).await?;
        if file.status == 200 && file.body.len() <= MAX_SOURCE {
            sources.push(file.body);
        }
    }
    Ok(sources)
}

/// The scripts a page links to, directly in its own folder.
fn links(base: &Url, html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut links = Vec::new();
    for (at, start) in lower.match_indices("href=") {
        let rest = &html[at + start.len()..];
        let Some(quote) = rest.chars().next().filter(|quote| ['"', '\''].contains(quote)) else { continue };
        let Some(link) = rest[1..].split(quote).next().and_then(|link| base.join(&link.replace("&amp;", "&")).ok()) else { continue };
        let name = link.as_str().strip_prefix(base.as_str()).unwrap_or_default();
        if name.to_ascii_lowercase().ends_with(".js") && !name.contains(['/', '?', '#']) && !links.contains(&link.to_string()) {
            links.push(link.into());
        }
    }
    links.truncate(MAX_FILES);
    links
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run<T>(task: impl std::future::Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(task)
    }

    #[test]
    fn a_page_of_a_web_server_lists_the_files() {
        let base = Url::parse("https://srv.firma.pl/luna/").unwrap();
        let iis = r#"<pre><A HREF="/">[To Parent Directory]</A><br> <A HREF="/luna/hello.js">hello.js</A><br><A HREF="/luna/web.config">x</A><A HREF="/luna/old/a.js">a</A></pre>"#;
        assert_eq!(links(&base, iis), ["https://srv.firma.pl/luna/hello.js"]);
        let nginx = r#"<a href="../">../</a><a href="hello.js">hello.js</a> <a href='b%20c.js'>b</a> <a href="https://evil.example/luna/x.js">x</a><a href="hello.js">again</a>"#;
        assert_eq!(links(&base, nginx), ["https://srv.firma.pl/luna/hello.js", "https://srv.firma.pl/luna/b%20c.js"]);
    }

    #[test]
    fn a_folder_offers_the_newest_version_of_each_extension() {
        let dir = std::env::temp_dir().join(format!("luna-store-{}", crate::servers::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = |id: &str, version: &str| {
            format!("/* luna-extension {{\"id\":\"{id}\",\"name\":\"{id}\",\"version\":\"{version}\",\"api\":1}} */")
        };
        for (name, text) in [
            ("a.js", script("one", "1.9.0")),
            ("b.js", script("one", "1.10.0")),
            ("c.js", script("two", "1.0.0")),
            ("d.js", "alert(1)".into()),
            ("e.txt", script("no", "1.0.0")),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let found = run(browse(dir.display().to_string(), None)).unwrap();
        assert_eq!(
            found.iter().map(|found| (found.manifest.id.as_str(), found.manifest.version.as_str())).collect::<Vec<_>>(),
            [("one", "1.10.0"), ("two", "1.0.0")]
        );
        assert!(
            is_newer(&found[0].manifest, &Manifest { version: "1.9.0".into(), ..found[0].manifest.clone() })
                && !is_newer(&found[0].manifest, &found[0].manifest)
        );
        assert!(run(browse("http://srv/luna".into(), None)).is_err(), "not without encryption");
        std::fs::remove_dir_all(dir).unwrap();
        assert!(run(browse("C:/there/is/no/such/folder".into(), None)).is_err());
    }
}
