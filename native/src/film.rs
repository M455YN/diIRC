//! Plays animated GIFs and WebPs, only while they are on screen and the window is in use.
//!
//! All frames of a film would take a hundred times the memory of its file. Here only the file is kept, and a thread of its
//! own prepares one frame ahead. It waits while nobody takes the frame, and ends when the picture is dropped.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::advanced::image::Handle;
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::metadata::LoopCount;
use image::{AnimationDecoder, Frames, ImageDecoder, ImageFormat};

use crate::media::round_corners;

/// Larger ones stay still. Two pictures of this size are in memory while one plays.
const MAX_FRAME_BYTES: u64 = 16 * 1024 * 1024;
/// Shorter frames are joined, so that there are about 15 a second at most: each one repaints a part of the window.
const SHORTEST: Duration = Duration::from_millis(66);
/// A frame may come this much early, so that several films change in one repaint of the window.
const EARLY: Duration = Duration::from_millis(10);
/// Avatars move slower: they are always there.
const FACE: Duration = Duration::from_millis(100);
/// When to look again for a frame that is not ready.
const LATE: Duration = Duration::from_millis(20);

/// Whether the window is in use. Like in Discord, everything stands still otherwise.
pub static PLAYS: AtomicBool = AtomicBool::new(false);

type Frame = (Handle, Duration);

#[derive(Debug)]
pub struct Film {
    file: Arc<[u8]>,
    /// The size to show it in.
    pixels: (u32, u32),
    corner: f32,
    shortest: Duration,
    play: Mutex<Play>,
}

#[derive(Debug, Default)]
struct Play {
    frames: Option<Receiver<Frame>>,
    shown: Option<Handle>,
    /// When the next frame is due.
    until: Option<Instant>,
    ended: bool,
}

/// The frames of a file that is small enough to play, and how many times to show them.
pub fn open<'a>(file: impl AsRef<[u8]> + 'a) -> Option<(u32, Frames<'a>)> {
    fn read<'a>(decoder: impl ImageDecoder + AnimationDecoder<'a>, more: u32) -> Option<(u32, Frames<'a>)> {
        let rounds = match decoder.loop_count() {
            LoopCount::Infinite => u32::MAX,
            LoopCount::Finite(count) => count.get().saturating_add(more),
        };
        (decoder.total_bytes() <= MAX_FRAME_BYTES).then(|| (rounds, decoder.into_frames()))
    }
    match image::guess_format(file.as_ref()).ok()? {
        // Here the number says how many times it is repeated after the first.
        ImageFormat::Gif => read(GifDecoder::new(Cursor::new(file)).ok()?, 1),
        ImageFormat::WebP => read(WebPDecoder::new(Cursor::new(file)).ok().filter(WebPDecoder::has_animation)?, 0),
        _ => None,
    }
}

/// Whether there is more than one frame to play.
pub fn is_film(file: &[u8]) -> bool {
    open(file).is_some_and(|(_, frames)| frames.take(2).filter(Result::is_ok).count() == 2)
}

/// How long a frame lasts. Browsers do the same with frames that claim to take no time.
pub fn duration(frame: &image::Frame) -> Duration {
    let (numerator, denominator) = frame.delay().numer_denom_ms();
    Duration::from_millis(match u64::from(numerator / denominator.max(1)) {
        0..=10 => 100,
        delay => delay,
    })
}

impl Film {
    pub fn new(file: Arc<[u8]>, pixels: (u32, u32), corner: f32) -> Self {
        Self { file, pixels, corner, shortest: SHORTEST, play: Mutex::default() }
    }

    /// Makes it an avatar.
    pub fn slow_down(&mut self) {
        self.shortest = FACE;
    }

    /// The current frame, once it has started.
    pub fn shown(&self) -> Option<Handle> {
        self.play.lock().unwrap_or_else(|error| error.into_inner()).shown.clone()
    }

    /// Goes on to the next frame when it is time. Returns when to come again.
    pub fn advance(&self, now: Instant) -> Option<Instant> {
        if PLAYS.load(Ordering::Relaxed) {
            self.go_on(now)
        } else {
            None
        }
    }

    fn go_on(&self, now: Instant) -> Option<Instant> {
        let mut play = self.play.lock().unwrap_or_else(|error| error.into_inner());
        if play.ended {
            return None;
        }
        if let Some(until) = play.until.filter(|until| *until > now + EARLY) {
            return Some(until);
        }
        let (file, pixels, corner, shortest) = (&self.file, self.pixels, self.corner, self.shortest);
        let frames = play.frames.get_or_insert_with(|| {
            let (send, frames) = sync_channel(0);
            let file = file.clone();
            // Without the thread the channel is closed, and the picture stays still.
            let _ = std::thread::Builder::new().name("film".into()).spawn(move || run(&file, pixels, corner, shortest, &send));
            frames
        });
        match frames.try_recv() {
            Ok((frame, delay)) => {
                play.shown = Some(frame);
                // After a pause it goes on from here instead of catching up.
                let next = play.until.map(|until| until + delay).filter(|next| *next > now).unwrap_or(now + delay);
                play.until = Some(next);
                Some(next)
            }
            Err(TryRecvError::Empty) => Some(now + LATE),
            Err(TryRecvError::Disconnected) => {
                play.ended = true;
                play.frames = None;
                None
            }
        }
    }
}

/// Sends the frames until nobody wants them or the film has ended.
fn run(file: &Arc<[u8]>, (width, height): (u32, u32), corner: f32, shortest: Duration, send: &SyncSender<Frame>) {
    let mut left = None;
    let mut delay = Duration::ZERO;
    // What earlier frames lasted above the shortest time. With it 20 frames a second become 15 and not 10.
    let mut spare = shortest / 2;
    loop {
        let Some((rounds, frames)) = open(file.clone()) else { return };
        let rounds = left.get_or_insert(rounds);
        let mut frames = frames.map_while(Result::ok).peekable();
        let mut is_empty = true;
        while let Some(frame) = frames.next() {
            is_empty = false;
            delay += duration(&frame);
            let is_last = *rounds == 1 && frames.peek().is_none();
            if delay + spare < shortest && !is_last {
                continue;
            }
            spare = (delay + spare).saturating_sub(shortest).min(shortest / 2);
            let mut pixels = frame.into_buffer();
            if pixels.dimensions() != (width, height) {
                pixels = image::imageops::thumbnail(&pixels, width, height);
            }
            round_corners(&mut pixels, corner);
            if send.send((Handle::from_rgba(width, height, pixels.into_raw()), std::mem::take(&mut delay))).is_err() {
                return;
            }
        }
        if *rounds != u32::MAX {
            *rounds -= 1;
        }
        if is_empty || *rounds == 0 {
            return;
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Rgba, RgbaImage};

    /// A GIF whose frames have these colours and times.
    pub fn gif(width: u32, height: u32, repeat: Repeat, frames: &[([u8; 3], u32)]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = GifEncoder::new(&mut file);
        encoder.set_repeat(repeat).unwrap();
        for ([r, g, b], time) in frames {
            let pixels = RgbaImage::from_pixel(width, height, Rgba([*r, *g, *b, 255]));
            encoder.encode_frame(image::Frame::from_parts(pixels, 0, 0, Delay::from_numer_denom_ms(*time, 1))).unwrap();
        }
        drop(encoder);
        file
    }

    const RED: [u8; 3] = [255, 0, 0];
    const GREEN: [u8; 3] = [0, 255, 0];
    const BLUE: [u8; 3] = [0, 0, 255];

    /// The colour in the middle of the current frame, and how long it lasts.
    fn step(film: &Film, now: &mut Instant) -> Option<([u8; 3], u128)> {
        let before = film.shown().map(|handle| handle.id());
        for _ in 0..500 {
            let next = film.go_on(*now)?;
            if film.shown().map(|handle| handle.id()) != before {
                let Some(Handle::Rgba { width, height, pixels, .. }) = film.shown() else { panic!("not pixels") };
                let middle = ((height / 2 * width + width / 2) * 4) as usize;
                let took = (next - *now).as_millis();
                *now = next;
                return Some(([pixels[middle], pixels[middle + 1], pixels[middle + 2]], took));
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("no frame came");
    }

    #[test]
    fn frames_come_in_their_time_and_start_again() {
        let file = gif(40, 20, Repeat::Infinite, &[(RED, 200), (GREEN, 0), (BLUE, 20), (RED, 20)]);
        assert!(is_film(&file));
        let film = Film::new(file.into(), (20, 10), 2.0);
        let mut now = Instant::now();
        for _ in 0..2 {
            assert_eq!(step(&film, &mut now), Some((RED, 200)));
            assert_eq!(step(&film, &mut now), Some((GREEN, 100)), "no time means a tenth of a second");
            assert_eq!(step(&film, &mut now), Some((RED, 40)), "two short ones are joined");
        }
        let shown = film.shown().unwrap().id();
        let due = film.go_on(now - Duration::from_millis(20)).unwrap();
        assert!(due == now && film.shown().unwrap().id() == shown, "too early");
        // Long out of sight: one step, not all that were missed.
        now += Duration::from_secs(60);
        assert_eq!(step(&film, &mut now), Some((RED, 200)));
    }

    #[test]
    fn fast_films_lose_frames_but_not_time() {
        for (time, most) in [(20, 16), (40, 16), (50, 16), (100, 10)] {
            let frames: Vec<_> = (0..1000 / time).map(|n| (if n % 2 == 0 { RED } else { BLUE }, time)).collect();
            let film = Film::new(gif(8, 8, Repeat::Finite(1), &frames).into(), (8, 8), 0.0);
            let mut now = Instant::now();
            let times: Vec<_> = std::iter::from_fn(|| step(&film, &mut now)).map(|(_, time)| time).collect();
            assert_eq!(times.iter().sum::<u128>(), 2000, "{time} ms");
            assert!((most * 2 - 4..=most * 2).contains(&times.len()), "{} frames of {time} ms", times.len());
        }
        // A quick blink still shows both of its pictures.
        let film = Film::new(gif(8, 8, Repeat::Infinite, &[(RED, 30), (BLUE, 30)]).into(), (8, 8), 0.0);
        let mut now = Instant::now();
        let seen: Vec<_> = (0..12).filter_map(|_| step(&film, &mut now)).map(|(color, _)| color).collect();
        assert!(seen.contains(&RED) && seen.contains(&BLUE), "{seen:?}");
    }

    #[test]
    fn a_film_ends_and_a_still_or_broken_one_does_not_play() {
        let file = gif(8, 8, Repeat::Finite(1), &[(RED, 70), (BLUE, 70)]);
        let film = Film::new(file.clone().into(), (8, 8), 0.0);
        let mut now = Instant::now();
        let seen: Vec<_> = std::iter::from_fn(|| step(&film, &mut now)).map(|(color, _)| color).collect();
        assert_eq!(seen, [RED, BLUE, RED, BLUE]);
        assert!(film.shown().is_some(), "the last frame stays");

        assert!(!is_film(&gif(8, 8, Repeat::Infinite, &[(RED, 50)])));
        assert!(!is_film(b"GIF89a") && !is_film(b""));
        let broken = Film::new(file[..file.len() / 3].to_vec().into(), (8, 8), 0.0);
        let mut now = Instant::now();
        while step(&broken, &mut now).is_some() {}
    }

    #[test]
    fn a_webp_plays_as_often_as_it_says() {
        use base64::Engine;
        // Red and blue, 100 ms each, twice.
        let file = "UklGRoQAAABXRUJQVlA4WAoAAAACAAAABwAABwAAQU5JTQYAAAD/////AgBBTk1GKAAAAAAAAAAAAAcAAAcAAGQAAAJWUDhMDwAAAC8HwAEABxD9j/4HIqL/AQBBTk1GKAAAAAAAAAAAAAcAAAcAAGQAAABWUDhMDwAAAC8HwAEABxDR//4HIqL/AQA=";
        let file = base64::engine::general_purpose::STANDARD.decode(file).unwrap();
        assert!(is_film(&file));
        let film = Film::new(file.into(), (8, 8), 0.0);
        let mut now = Instant::now();
        let seen: Vec<_> = std::iter::from_fn(|| step(&film, &mut now)).collect();
        assert_eq!(seen, [(RED, 100), (BLUE, 100), (RED, 100), (BLUE, 100)]);

        let mut still = Vec::new();
        RgbaImage::new(4, 4).write_to(&mut Cursor::new(&mut still), ImageFormat::WebP).unwrap();
        assert!(!is_film(&still));
    }

    #[test]
    fn the_thread_ends_with_the_picture() {
        let file: Arc<[u8]> = gif(8, 8, Repeat::Infinite, &[(RED, 50), (BLUE, 50)]).into();
        let film = Film::new(file.clone(), (8, 8), 0.0);
        step(&film, &mut Instant::now());
        assert!(Arc::strong_count(&file) > 2);
        drop(film);
        let ended = (0..500).any(|_| {
            std::thread::sleep(Duration::from_millis(5));
            Arc::strong_count(&file) == 1
        });
        assert!(ended);
    }
}
