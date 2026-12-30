//! Makes a moving avatar: a GIF of 32×32 that is small enough to travel in messages, as `src/lib/avatar-image.ts` does.

use std::borrow::Cow;
use std::collections::HashMap;

use gif::{DisposalMethod, Encoder, Frame, Repeat};
use image::imageops::FilterType;
use image::{DynamicImage, RgbaImage};

use crate::film;

/// Smaller than still ones, whose side is 64.
const SIDE: u16 = 32;
const MAX_FRAMES: usize = 60;
/// Of a longer film only the start is used.
const MAX_READ: usize = 1000;

type Color = [u8; 3];

struct Step {
    pixels: RgbaImage,
    /// In hundredths of a second.
    time: u64,
}

/// None when the file is not animated or does not get small enough: first it loses colours, then frames.
pub fn animated(file: &[u8], max_bytes: usize) -> Option<Vec<u8>> {
    if !film::is_film(file) {
        return None;
    }
    let (_, frames) = film::open(file)?;
    let side = u32::from(SIDE);
    let steps: Vec<_> = frames
        .map_while(Result::ok)
        .take(MAX_READ)
        .map(|frame| {
            let time = film::duration(&frame).as_millis() as u64 / 10;
            Step {
                pixels: DynamicImage::ImageRgba8(frame.into_buffer()).resize_to_fill(side, side, FilterType::Lanczos3).into_rgba8(),
                time,
            }
        })
        .collect();
    let steps = every(steps.len().div_ceil(MAX_FRAMES), &steps);
    [1, 2, 3, 4, 6, 8, 12]
        .into_iter()
        .map(|step| every(step, &steps))
        .take_while(|steps| steps.len() > 1)
        .find_map(|steps| [128, 64, 32, 16, 8].into_iter().find_map(|colors| encode(&steps, colors).filter(|file| file.len() <= max_bytes)))
}

/// Leaves one frame of so many; it lasts as long as all of them.
fn every(count: usize, steps: &[Step]) -> Vec<Step> {
    steps
        .chunks(count.max(1))
        .map(|group| Step { pixels: group[0].pixels.clone(), time: group.iter().map(|step| step.time).sum() })
        .collect()
}

fn encode(steps: &[Step], colors: usize) -> Option<Vec<u8>> {
    // The last one is transparent.
    let clear = (colors - 1) as u8;
    let mut palette = palette(steps, colors - 1);
    let mut known = HashMap::new();
    let mut nearest = |[r, g, b, a]: [u8; 4]| {
        if a < 128 {
            return clear;
        }
        *known.entry([r, g, b]).or_insert_with(|| {
            let far = |color: &Color| color.iter().zip([r, g, b]).map(|(a, b)| u32::from(a.abs_diff(b)).pow(2)).sum::<u32>();
            (0..palette.len()).min_by_key(|index| far(&palette[*index])).unwrap_or(0) as u8
        })
    };
    let shots: Vec<Vec<u8>> = steps.iter().map(|step| step.pixels.pixels().map(|pixel| nearest(pixel.0)).collect()).collect();
    palette.resize(colors, [0; 3]);
    let has_holes = shots.iter().flatten().any(|index| *index == clear);

    let mut file = Vec::new();
    let mut encoder = Encoder::new(&mut file, SIDE, SIDE, palette.as_flattened()).ok()?;
    encoder.set_repeat(Repeat::Infinite).ok()?;
    for (number, (shot, step)) in shots.iter().zip(steps).enumerate() {
        // Only what changed is stored, unless parts are transparent: then every frame starts from nothing.
        let buffer = match number.checked_sub(1).map(|before| &shots[before]).filter(|_| !has_holes) {
            Some(before) => Cow::Owned(shot.iter().zip(before).map(|(new, old)| if new == old { clear } else { *new }).collect()),
            None => Cow::Borrowed(shot.as_slice()),
        };
        let dispose = if has_holes { DisposalMethod::Background } else { DisposalMethod::Keep };
        let delay = step.time.clamp(2, u16::MAX.into()) as u16;
        encoder
            .write_frame(&Frame { delay, dispose, transparent: Some(clear), width: SIDE, height: SIDE, buffer, ..Frame::default() })
            .ok()?;
    }
    drop(encoder);
    Some(file)
}

/// At most so many colours that stand for all in the frames: the group with the widest range is halved again and again.
fn palette(steps: &[Step], count: usize) -> Vec<Color> {
    let mut colors: HashMap<Color, usize> = HashMap::new();
    for pixel in steps.iter().flat_map(|step| step.pixels.pixels()).filter(|pixel| pixel.0[3] >= 128) {
        *colors.entry([pixel.0[0], pixel.0[1], pixel.0[2]]).or_default() += 1;
    }
    let mut colors: Vec<_> = colors.into_iter().collect();
    colors.sort_unstable();
    let widest = |group: &[(Color, usize)]| {
        let range = |channel: usize| {
            let values = || group.iter().map(|(color, _)| color[channel]);
            values().max().unwrap_or(0) - values().min().unwrap_or(0)
        };
        (0..3).map(|channel| (range(channel), channel)).max().unwrap_or_default()
    };
    let mut groups = vec![(widest(&colors), colors)];
    while groups.len() < count {
        let Some(index) = (0..groups.len()).max_by_key(|index| groups[*index].0 .0).filter(|index| groups[*index].0 .0 > 0) else { break };
        let ((_, channel), mut group) = groups.swap_remove(index);
        group.sort_by_key(|(color, _)| color[channel]);
        let half = group.iter().map(|(_, count)| count).sum::<usize>() / 2;
        let mut seen = 0;
        let cut = group
            .iter()
            .take_while(|(_, count)| {
                seen += count;
                seen <= half
            })
            .count()
            .clamp(1, group.len() - 1);
        let rest = group.split_off(cut);
        groups.extend([group, rest].map(|group| (widest(&group), group)));
    }
    let average = |group: &[(Color, usize)]| {
        let all = group.iter().map(|(_, count)| count).sum::<usize>().max(1);
        [0, 1, 2]
            .map(|channel| ((group.iter().map(|(color, count)| usize::from(color[channel]) * count).sum::<usize>() + all / 2) / all) as u8)
    };
    groups.iter().map(|(_, group)| average(group)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::{Delay, Rgba};

    fn film(side: u32, count: u32, pixel: impl Fn(u32, u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = GifEncoder::new_with_speed(&mut file, 30);
        encoder.set_repeat(Repeat::Infinite).unwrap();
        for frame in 0..count {
            let pixels = RgbaImage::from_fn(side, side, |x, y| Rgba(pixel(frame, x, y)));
            encoder.encode_frame(image::Frame::from_parts(pixels, 0, 0, Delay::from_numer_denom_ms(50, 1))).unwrap();
        }
        drop(encoder);
        file
    }

    /// The number of frames, their whole time, and the middle of the first and the last.
    fn read(file: &[u8]) -> (usize, u64, [u8; 4], [u8; 4]) {
        let frames: Vec<_> = film::open(file).unwrap().1.map(Result::unwrap).collect();
        let middle = |frame: &image::Frame| frame.buffer().get_pixel(16, 16).0;
        assert_eq!(frames[0].buffer().dimensions(), (32, 32));
        (
            frames.len(),
            frames.iter().map(|frame| film::duration(frame).as_millis() as u64).sum(),
            middle(&frames[0]),
            middle(&frames[frames.len() - 1]),
        )
    }

    #[test]
    fn a_moving_face_fits_and_keeps_its_colours_and_time() {
        // A blue square that turns red, on green.
        let simple = film(96, 10, |frame, x, y| {
            if x.abs_diff(48) < 20 && y.abs_diff(48) < 20 {
                if frame < 5 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                }
            } else {
                [0, 200, 0, 255]
            }
        });
        let made = animated(&simple, 5000).unwrap();
        assert!(made.len() <= 5000);
        let (count, time, first, last) = read(&made);
        assert_eq!((count, time), (10, 500));
        assert!(first[2] > 230 && first[0] < 25 && last[0] > 230 && last[2] < 25, "{first:?} {last:?}");

        // Noise is the hardest: it loses colours and frames, but not time.
        let noise = film(40, 90, |frame, x, y| {
            let n = (frame * 7919 + x * 104_729 + y * 1_299_709).wrapping_mul(2_654_435_761);
            [(n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, 255]
        });
        let made = animated(&noise, 5000);
        assert!(made.is_none_or(|made| made.len() <= 5000 && read(&made).1 == 4500));

        // What is transparent stays so in every frame.
        let hole = film(32, 4, |frame, x, _| if x / 8 == frame { [255, 0, 0, 255] } else { [0; 4] });
        let (count, _, first, last) = read(&animated(&hole, 5000).unwrap());
        assert_eq!((count, first[3], last[3]), (4, 0, 0));
        assert!(animated(&film(32, 1, |_, _, _| [9, 9, 9, 255]), 5000).is_none(), "a still one");
    }
}
