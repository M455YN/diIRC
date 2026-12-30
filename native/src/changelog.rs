//! The notes of all versions, from the same places as in `src/lib/changelog-service.ts`.

use std::collections::HashSet;
use std::time::Instant;

use iced::Task;
use semver::Version;
use serde_json::Value;

use crate::servers::Channel;
use crate::settings::Looking;
use crate::update::{self, Release};
use crate::view::t;
use crate::{App, Message, Offer};

const RELEASES: &str = "https://api.github.com/repos/M455YN/diIRC/releases?per_page=50";
/// The notes of the original project, one file for every version.
const OFFICIAL: &str = "https://api.github.com/gists/fcb9ad4e53791a8c0295f4308fff1159";

#[derive(Debug, Clone, PartialEq)]
pub struct Notes {
    pub version: Version,
    pub official: bool,
    pub parts: Vec<Part>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text(String),
    Image(String),
}

/// The open window. Closing it frees the notes.
pub struct Window {
    pub notes: Vec<Notes>,
    pub loading: Option<Instant>,
    pub error: Option<String>,
    pub unfolded: HashSet<Version>,
    pub looking: Looking,
    pub found: Option<Box<Release>>,
}

#[derive(Debug, Clone)]
pub enum Do {
    /// Opens the window or loads the notes again.
    Load,
    Loaded(Result<Vec<Notes>, String>),
    Unfold(Version),
    Look,
    Looked(Result<Option<Box<Release>>, String>),
    Offer,
}

impl App {
    pub fn change_changelog(&mut self, action: Do) -> Task<Message> {
        if matches!(action, Do::Load) {
            let window = self.changelog.get_or_insert_with(|| Window {
                notes: Vec::new(),
                loading: None,
                error: None,
                unfolded: HashSet::new(),
                looking: Looking::No,
                found: None,
            });
            window.loading = Some(Instant::now());
            window.error = None;
            return Task::perform(load(self.client.channel == Channel::Official), |result| Message::Changelog(Do::Loaded(result)));
        }
        // Answers may come after the window was closed.
        let Some(window) = &mut self.changelog else { return Task::none() };
        match action {
            Do::Load => {}
            Do::Loaded(result) => {
                window.loading = None;
                match result {
                    Ok(notes) => {
                        if window.notes.is_empty() {
                            window.unfolded.extend(notes.first().map(|newest| newest.version.clone()));
                        }
                        window.notes = notes;
                    }
                    Err(error) => window.error = Some(error),
                }
            }
            Do::Unfold(version) => {
                if !window.unfolded.remove(&version) {
                    window.unfolded.insert(version);
                }
            }
            Do::Look => {
                window.looking = Looking::Now;
                return Task::perform(update::check_now(self.client.clone()), |result| Message::Changelog(Do::Looked(result)));
            }
            Do::Looked(Ok(Some(release))) => {
                window.looking = Looking::No;
                window.found = Some(release);
            }
            Do::Looked(result) => window.looking = Looking::Done(result.map(|_| ())),
            Do::Offer => {
                if let Some(release) = window.found.take() {
                    self.changelog = None;
                    self.offer = Some(Offer { release, installing: false, error: None });
                }
            }
        }
        Task::none()
    }
}

async fn load(only_official: bool) -> Result<Vec<Notes>, String> {
    let client = update::client()?;
    if only_official {
        return Ok(merge(Vec::new(), from_gist(&fetch(&client, OFFICIAL).await?)));
    }
    let (own, official) = iced::futures::future::join(fetch(&client, RELEASES), fetch(&client, OFFICIAL)).await;
    // The notes of the original project are only an addition.
    Ok(merge(from_releases(&own?), official.map(|gist| from_gist(&gist)).unwrap_or_default()))
}

async fn fetch(client: &reqwest::Client, url: &str) -> Result<Value, String> {
    let failed = |error: String| {
        if error.starts_with("403") || error.starts_with("429") {
            t("GitHub rate limit reached. Please try again later.", "Osiągnięto limit zapytań GitHub. Spróbuj ponownie później.")
                .to_string()
        } else {
            error
        }
    };
    let bytes = update::get(client, url).await.map_err(failed)?.ok_or("404")?;
    serde_json::from_slice(&bytes).map_err(|error| error.to_string())
}

/// The notes describe two programs: what comes first is for both, then follow parts under `# Wersja natywna` and
/// `# Wersja Tauri`. Leaves out the part of the Tauri client, as `src/lib/release-notes.ts` leaves out ours.
pub fn native_part(text: &str) -> String {
    let mut is_ours = true;
    let lines = text.lines().filter(|line| {
        if line.starts_with("# ") {
            is_ours = !line.to_lowercase().contains("tauri");
        }
        is_ours
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn notes(version: &str, official: bool, text: &str) -> Option<Notes> {
    let version = Version::parse(version.trim().trim_start_matches(['v', 'V'])).ok()?;
    Some(Notes { version, official, parts: parts(&text.replace('\r', "")) })
}

fn from_releases(releases: &Value) -> Vec<Notes> {
    let releases = releases.as_array().into_iter().flatten().filter(|release| release["draft"] != true);
    releases
        .filter_map(|release| notes(release["tag_name"].as_str()?, false, &native_part(release["body"].as_str().unwrap_or_default())))
        .collect()
}

fn from_gist(gist: &Value) -> Vec<Notes> {
    let files = gist["files"].as_object().into_iter().flatten();
    files.filter_map(|(name, file)| notes(name.strip_suffix(".md")?, true, file["content"].as_str()?)).collect()
}

/// The newest first. A version that is in both places counts as ours.
fn merge(mut own: Vec<Notes>, official: Vec<Notes>) -> Vec<Notes> {
    let more: Vec<_> = official.into_iter().filter(|other| own.iter().all(|notes| notes.version != other.version)).collect();
    own.extend(more);
    own.sort_by(|a, b| b.version.cmp(&a.version));
    own
}

/// Takes the images `![text](address)` out of the text, so they can be shown at their places.
fn parts(text: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let mut done = 0;
    let mut from = 0;
    while let Some(start) = text[from..].find("![").map(|at| from + at) {
        from = start + 2;
        let line = text[start..].lines().next().unwrap_or_default();
        let Some(address) = line.find("](").map(|at| at + 2) else { continue };
        let Some(end) = line[address..].find(')').map(|at| address + at) else { continue };
        out.push(Part::Text(text[done..start].trim_end().to_string()));
        out.push(Part::Image(line[address..end].to_string()));
        done = start + end + 1;
        from = done;
    }
    out.push(Part::Text(text[done..].trim_start_matches('\n').trim_end().to_string()));
    out.retain(|part| !matches!(part, Part::Text(text) if text.trim().is_empty()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn notes_of_both_places_are_sorted_by_version() {
        let own = json!([
            { "tag_name": "v0.3.5-9", "body": "dziewięć\r\n" },
            { "tag_name": "v0.3.5-10", "body": null },
            { "tag_name": "v0.3.5-11", "body": "szkic", "draft": true },
            { "tag_name": "nightly", "body": "x" },
            { "tag_name": "v0.3.4", "body": "nasze" },
        ]);
        let gist =
            json!({ "files": { "v0.3.4.md": { "content": "ich" }, "v0.3.0.md": { "content": "stare" }, "docs.md": { "content": "x" } } });
        let all = merge(from_releases(&own), from_gist(&gist));
        let all: Vec<_> = all.into_iter().map(|notes| (notes.version.to_string(), notes.official, notes.parts)).collect();
        let expected = [("0.3.5-10", false, ""), ("0.3.5-9", false, "dziewięć"), ("0.3.4", false, "nasze"), ("0.3.0", true, "stare")];
        assert_eq!(all, expected.map(|(version, official, text)| (version.to_string(), official, parts(text))));
        assert!(from_releases(&json!({ "message": "error" })).is_empty());
    }

    #[test]
    fn the_part_of_the_other_client_is_left_out() {
        let text = "# Luna IRC v1\r\n- both\r\n# Wersja Tauri\r\n## Nowości\r\n- theirs\r\n# Wersja natywna\r\n- ours\r\n";
        assert_eq!(native_part(text), "# Luna IRC v1\n- both\n# Wersja natywna\n- ours");
        assert_eq!(native_part("- feat: Tauri\n## Tauri\n- x"), "- feat: Tauri\n## Tauri\n- x");
    }

    #[test]
    fn images_are_taken_out_of_the_text() {
        let text = |text: &str| Part::Text(text.into());
        let image = |address: &str| Part::Image(address.into());
        assert_eq!(
            parts("- a\n  ![b](https://c/ż.png)\n  ![d](e)\n- f\n"),
            [text("- a"), image("https://c/ż.png"), image("e"), text("- f")]
        );
        assert_eq!(parts("![x\n](y) ![z](w"), [text("![x\n](y) ![z](w")]);
        assert!(parts("").is_empty());
    }
}
