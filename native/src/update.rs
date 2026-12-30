//! Updates from the releases on GitHub, where every version of the Tauri client comes with a native one.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use base64::Engine;
use minisign_verify::{PublicKey, Signature};
use reqwest::{Client, StatusCode};
use semver::Version;

use crate::servers::{Channel, Client as Settings, Updates};
use crate::view::t;

const RELEASES: &str = "https://github.com/M455YN/diIRC/releases";
/// Signs both clients: the `skipahead` key in `src/lib/update-service.ts`.
const KEY: &str = "RWSfd2KQniJf6k545hMCN8kxsw1cJlkUMGfOG+wQjRWbcoTHGZWt7FK4";
/// The channel of the original project, from `src-tauri/tauri.conf.json`.
const OFFICIAL_MANIFEST: &str = "https://irc-update.a15-5fc.workers.dev/";
const OFFICIAL_RELEASES: &str = "https://github.com/TheStami/diIRC/releases";
const OFFICIAL_KEY: &str = "RWSpX2B0JirSrON1MuH7vvAcVkT2LwHY6840FOfMF3YlrDqVM9xywVeY";
/// Where the manifest is in the releases of GitHub.
const LATEST: &str = "/latest/download/latest.json";
const MAX_BYTES: usize = 200 * 1024 * 1024;

/// Set when the program should start again after its window is gone and its connections are closed.
pub static RESTART: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, Clone)]
pub struct Release {
    pub version: Version,
    pub notes: String,
    signature: String,
    source: Source,
}

/// Where versions come from and who signs them.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    manifest: String,
    /// The releases on GitHub. Without them the files are next to the manifest.
    releases: Option<String>,
    key: String,
}

impl Source {
    pub fn of(client: &Settings) -> Self {
        let url = client.custom_update_url.trim();
        match client.channel {
            Channel::Official => {
                Self { manifest: OFFICIAL_MANIFEST.into(), releases: Some(OFFICIAL_RELEASES.into()), key: OFFICIAL_KEY.into() }
            }
            Channel::Custom if !url.is_empty() => {
                let key = client.custom_update_key.trim();
                Self {
                    manifest: url.into(),
                    releases: url.strip_suffix(LATEST).map(Into::into),
                    key: if key.is_empty() { KEY.into() } else { bare_key(key) },
                }
            }
            Channel::Skipahead | Channel::Custom => {
                Self { manifest: format!("{RELEASES}{LATEST}"), releases: Some(RELEASES.into()), key: KEY.into() }
            }
        }
    }

    fn file(&self, version: &Version, name: &str) -> String {
        match &self.releases {
            Some(releases) => format!("{releases}/download/v{version}/{name}"),
            None => format!("{}/{name}", self.manifest.rsplit_once('/').map_or("", |(folder, _)| folder)),
        }
    }
}

impl Release {
    /// The page to download it by hand.
    pub fn page(&self) -> &str {
        self.source.releases.as_deref().unwrap_or(&self.source.manifest)
    }
}

/// The Tauri client writes a key as the whole file with it in Base64.
fn bare_key(key: &str) -> String {
    let file = base64::engine::general_purpose::STANDARD.decode(key).ok().and_then(|file| String::from_utf8(file).ok());
    file.as_deref().unwrap_or(key).trim().lines().last().unwrap_or_default().trim().to_string()
}

pub fn current() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo checks the version")
}

/// The file of this system in a release; the names come from `.github/workflows/release.yml`.
fn file_name(version: &Version) -> Option<String> {
    let system = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "x64.exe",
        ("linux", "x86_64") => "linux_x64",
        _ => return None,
    };
    Some(format!("luna-native_{version}_{system}"))
}

pub fn client() -> Result<Client, String> {
    let builder = Client::builder().user_agent("luna-native").https_only(true);
    builder.connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(30)).build().map_err(|error| error.to_string())
}

/// Looks for a newer version. Problems are not reported: without a network there is simply nothing to offer.
pub async fn check(settings: Settings) -> Option<Box<Release>> {
    // First the window and the connections. By now the replaced program has ended too.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::remove_file(beside(&exe, ".old"));
    }
    if settings.updates == Updates::Off {
        None
    } else {
        check_now(settings).await.ok()?
    }
}

/// Looks for a newer version when the user asks for it.
pub async fn check_now(settings: Settings) -> Result<Option<Box<Release>>, String> {
    let found = find(&client()?, Source::of(&settings), &current(), settings.channel_switched).await?;
    Ok(found.map(Box::new))
}

/// `any` also takes an older version.
async fn find(client: &Client, source: Source, current: &Version, any: bool) -> Result<Option<Release>, String> {
    let failed = |error: String| format!("{}: {error}", t("The check failed", "Sprawdzenie nie powiodło się"));
    let manifest = get(client, &source.manifest).await.and_then(|manifest| manifest.ok_or("404".into())).map_err(failed)?;
    let manifest: serde_json::Value = serde_json::from_slice(&manifest).map_err(|error| failed(error.to_string()))?;
    let version = manifest["version"].as_str().unwrap_or_default().trim_start_matches('v');
    let version = Version::parse(version).map_err(|error| failed(error.to_string()))?;
    if version == *current || version < *current && !any {
        return Ok(None);
    }
    let missing = || format!("{} v{version}", t("There is no native Luna in", "Nie ma natywnej Luny w wersji"));
    let name = file_name(&version).ok_or_else(missing)?;
    // The official releases have only the Tauri client so far.
    let signature = get(client, &format!("{}.sig", source.file(&version, &name))).await.map_err(failed)?.ok_or_else(missing)?;
    let signature = String::from_utf8(signature).map_err(|error| failed(error.to_string()))?;
    // Without the marks of Markdown.
    let notes = crate::changelog::native_part(manifest["notes"].as_str().unwrap_or_default()).replace("**", "");
    let notes: Vec<_> =
        notes.lines().map(|line| if line.starts_with('#') { line.trim_start_matches('#').trim() } else { line.trim_end() }).collect();
    Ok(Some(Release { version, notes: notes.join("\n").trim().to_string(), signature, source }))
}

/// Downloads the new version and puts it in the place of this program.
pub async fn install(release: Release) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|error| error.to_string())?;
    let program = download(&client()?, &release).await?;
    replace(&exe, &program).map_err(|error| format!("{}: {error}", exe.display()))?;
    let _ = RESTART.set(exe);
    Ok(())
}

async fn download(client: &Client, release: &Release) -> Result<Vec<u8>, String> {
    let name = file_name(&release.version).ok_or("no version for this system")?;
    let program = get(client, &release.source.file(&release.version, &name)).await?.ok_or("the file is missing")?;
    verify(&release.source.key, &program, &release.signature, &name)?;
    Ok(program)
}

/// None when there is no such file.
pub async fn get(client: &Client, url: &str) -> Result<Option<Vec<u8>>, String> {
    let mut response = client.get(url).send().await.map_err(|error| error.to_string())?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(response.status().to_string());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_BYTES {
            return Err("the file is too large".into());
        }
    }
    Ok(Some(bytes))
}

/// Checks who made the file and that it is the one asked for: the same key also signs the Tauri client and
/// older versions, and the signed comment holds the name of the file.
fn verify(key: &str, program: &[u8], signature: &str, name: &str) -> Result<(), String> {
    let signature = base64::engine::general_purpose::STANDARD.decode(signature.trim()).map_err(|error| error.to_string())?;
    let signature = Signature::decode(&String::from_utf8_lossy(&signature)).map_err(|error| error.to_string())?;
    let key = PublicKey::from_base64(key).map_err(|error| error.to_string())?;
    key.verify(program, &signature, false).map_err(|error| error.to_string())?;
    let signed = signature.trusted_comment().split('\t').find_map(|part| part.strip_prefix("file:"));
    if signed != Some(name) {
        return Err("the signature is for another file".into());
    }
    Ok(())
}

fn beside(exe: &Path, ending: &str) -> PathBuf {
    let mut path = exe.as_os_str().to_owned();
    path.push(ending);
    path.into()
}

/// Windows does not allow overwriting a running program, but it does allow renaming it.
fn replace(exe: &Path, program: &[u8]) -> std::io::Result<()> {
    let (new, old) = (beside(exe, ".new"), beside(exe, ".old"));
    let mut file = std::fs::File::create(&new)?;
    file.write_all(program)?;
    file.sync_all()?;
    drop(file);
    std::fs::set_permissions(&new, std::fs::metadata(exe)?.permissions())?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old)?;
    std::fs::rename(&new, exe).inspect_err(|_| {
        let _ = std::fs::rename(&old, exe);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with `tauri signer sign` and a key used only here.
    const TEST_KEY: &str = "RWRFvBRbP/0TRv048q6xttkxbSgKP2WB7ZUJ6LLwwCzQEx//bul0+H9S";
    const NAME: &str = "luna-native_9.9.9-1_x64.exe";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVSRnZCUmJQLzBUUnRBYTZjeEFpU1lacytSa1grSGVPdEJaZGxPRHVzSHliNTJjMTJ4dDZ2aWpMbUFyUGYyYVFZM3k0M1FGSkgwNFMxeEMvUEFienRZeTN1T2V2Q05SWnc0PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NTY0NTg2CWZpbGU6bHVuYS1uYXRpdmVfOS45LjktMV94NjQuZXhlCkJnUGJQMS9yZk9oaTRvTmhXaitjU3ZBa1Q3clpHcHZYNmxUckJRcWhKeUh6SWhIWURPOHYwb0JMd3JJcHNuV1ZwUXVrYWREUnUvZXJ6cjlBMFFTRUFRPT0K";

    #[test]
    fn only_the_right_file_from_the_right_key_is_accepted() {
        assert_eq!(verify(TEST_KEY, b"new program", SIGNATURE, NAME), Ok(()));
        assert!(verify(TEST_KEY, b"new pr0gram", SIGNATURE, NAME).is_err(), "changed");
        assert!(verify(KEY, b"new program", SIGNATURE, NAME).is_err(), "signed by someone else");
        assert!(verify(TEST_KEY, b"new program", SIGNATURE, "luna-native_9.9.9-2_x64.exe").is_err(), "an older version under a newer name");
        for broken in ["", "x", "eA=="] {
            assert!(verify(TEST_KEY, b"new program", broken, NAME).is_err());
        }
    }

    #[test]
    fn every_channel_has_its_own_place_and_key() {
        let of = |channel, url: &str, key: &str| {
            Source::of(&Settings { channel, custom_update_url: url.into(), custom_update_key: key.into(), ..Settings::default() })
        };
        let version = Version::parse("1.2.3").unwrap();
        let own = of(Channel::Skipahead, "https://x/y.json", "k");
        assert_eq!((own.key.as_str(), own.file(&version, "f")), (KEY, format!("{RELEASES}/download/v1.2.3/f")));
        assert_eq!(of(Channel::Official, "", "").key, OFFICIAL_KEY);
        assert_eq!(of(Channel::Custom, " ", ""), own, "nothing was entered yet");
        let custom = of(Channel::Custom, "https://a.example/luna/latest.json", "");
        assert_eq!((custom.key.as_str(), custom.file(&version, "f").as_str()), (KEY, "https://a.example/luna/f"));
        assert_eq!(
            of(Channel::Custom, "https://github.com/a/b/releases/latest/download/latest.json", "").file(&version, "f"),
            "https://github.com/a/b/releases/download/v1.2.3/f"
        );
        // As the Tauri client writes it, and alone.
        let file = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEFDRDIyQTI2NzQ2MDVGQTkKUldTcFgyQjBKaXJTck9OMU11SDd2dkFjVmtUMkx3SFk2ODQwRk9mTUYzWWxyRHFWTTl4eXdWZVkK";
        assert_eq!((bare_key(file).as_str(), bare_key(OFFICIAL_KEY).as_str()), (OFFICIAL_KEY, OFFICIAL_KEY));
    }

    #[test]
    fn a_program_is_replaced_and_the_old_one_kept_until_the_next_start() {
        let folder = std::env::temp_dir().join(format!("luna-update-{}", crate::servers::new_id()));
        std::fs::create_dir_all(&folder).unwrap();
        let exe = folder.join("luna-native_0.3.5-19_linux_x64");
        std::fs::write(&exe, "1").unwrap();
        for (before, after) in [("1", "2"), ("2", "3")] {
            replace(&exe, after.as_bytes()).unwrap();
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), after);
            assert_eq!(std::fs::read_to_string(beside(&exe, ".old")).unwrap(), before);
        }
        assert!(!beside(&exe, ".new").exists());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn newer_releases_are_found() {
        use std::io::Read;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let releases = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut stream in server.incoming().flatten() {
                let mut request = [0; 2048];
                let length = stream.read(&mut request).unwrap_or_default();
                let request = String::from_utf8_lossy(&request[..length]).into_owned();
                let (status, body) = match request.split(' ').nth(1).unwrap_or_default() {
                    "/latest/download/latest.json" => {
                        ("200 OK", r##"{"version":"0.3.5-20","notes":"# Luna\r\n## Nowości\r\n- **Nowe**\r\n# Wersja Tauri\r\n- x"}"##)
                    }
                    path if path.starts_with("/download/v0.3.5-20/luna-native_0.3.5-20_") && path.ends_with(".sig") => {
                        ("200 OK", SIGNATURE)
                    }
                    path if path.starts_with("/download/v0.3.5-20/luna-native_0.3.5-20_") => ("200 OK", "new program"),
                    _ => ("404 Not Found", ""),
                };
                let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let client = Client::builder().no_proxy().build().unwrap();
        let look = |releases: &str, current: &str| {
            let source = Source { manifest: format!("{releases}{LATEST}"), releases: Some(releases.into()), key: TEST_KEY.into() };
            runtime.block_on(find(&client, source, &Version::parse(current).unwrap(), false))
        };
        let release = look(&releases, "0.3.5-19").unwrap().unwrap();
        assert_eq!((release.version.to_string().as_str(), release.notes.as_str()), ("0.3.5-20", "Luna\nNowości\n- Nowe"));
        assert!(look(&releases, "0.3.5-9").unwrap().is_some(), "20 is more than 9");
        for current in ["0.3.5-20", "0.3.5", "0.4.0-1"] {
            assert!(look(&releases, current).unwrap().is_none(), "{current}");
        }
        assert!(look(&format!("{releases}/missing"), "0.3.5-19").is_err());
        // After a change of the channel an older version is offered too, but never the same one.
        let any = |current: &str| {
            runtime.block_on(find(&client, release.source.clone(), &Version::parse(current).unwrap(), true)).unwrap().is_some()
        };
        assert!(any("0.4.0-1") && any("0.3.5-19") && !any("0.3.5-20"));
        // A place without the native client says so.
        let other = Source { releases: None, ..release.source.clone() };
        let error = runtime.block_on(find(&client, other, &Version::parse("0.3.5-19").unwrap(), false)).unwrap_err();
        assert!(error.ends_with("v0.3.5-20"), "{error}");
        // Signed by the right key, but for version 9.9.9-1.
        assert!(runtime.block_on(download(&client, &release)).is_err());
    }
}
