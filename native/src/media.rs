//! Previews of links in the chat, as in the React client: images, videos, YouTube and web pages.
//! Finds out what a link is, downloads it and keeps the pictures that were shown last.

use crate::tiles::Place;
use iced::Size;
use std::collections::{HashMap, HashSet};

mod decode;
mod download;
mod kind;
mod page;
mod small;

use decode::MIN_PACKED_BYTES;
pub use decode::{round_corners, Packed, Picture};
pub use download::{load, save, unpack, use_headers};
pub use kind::{file_name, kind, Kind};
pub use page::{Page, Tweet};
pub use small::{face, logo, logo_from, read_face, read_logo, thumbnail};

/// The largest preview in the chat.
pub const PREVIEW: Size = Size::new(448.0, 320.0);
/// The size of video previews.
pub const VIDEO: Size = Size::new(448.0, 252.0);
/// Pictures out of sight that are kept in memory, most of them compressed; older ones are downloaded again when scrolled to.
const MAX_KEPT_BYTES: usize = 8 * 1024 * 1024;
const CORNER: f32 = 8.0;
pub const AVATAR: f32 = 40.0;
/// The side of the image on a file that is being attached.
pub const THUMBNAIL: f32 = 56.0;

/// How to get a preview that came into view.
pub enum Source {
    Kept(Packed),
    Network,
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
        let mut far: Vec<_> = self
            .entries
            .iter_mut()
            .filter(|(url, (state, _))| is_picture(state) && !self.near.contains(*url))
            .map(|(_, entry)| entry)
            .collect();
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

#[cfg(test)]
mod tests;
