//! The notification sounds, made from the same notes as in `notification-sound.ts`.

use std::path::Path;

use crate::alerts::Tone;

const RATE: u32 = 44_100;

struct Note {
    from: f32,
    to: f32,
    triangle: bool,
    gain: f32,
    delay: f32,
    duration: f32,
}

fn notes(tone: Tone) -> Vec<Note> {
    let sine = |from, gain, delay, duration| Note { from, to: from, triangle: false, gain, delay, duration };
    match tone {
        Tone::Chime => vec![sine(659.25, 0.12, 0.0, 0.35), sine(880.0, 0.15, 0.1, 0.35)],
        Tone::Ping => vec![sine(1046.5, 0.15, 0.0, 0.25)],
        Tone::Bell => vec![sine(587.33, 0.12, 0.0, 0.6), sine(880.0, 0.12, 0.0, 0.6)],
        Tone::Pop => vec![Note { to: 800.0, ..sine(400.0, 0.2, 0.0, 0.1) }],
        Tone::Marimba => vec![
            Note { triangle: true, ..sine(523.25, 0.16, 0.0, 0.3) },
            Note { triangle: true, ..sine(783.99, 0.13, 0.12, 0.4) },
        ],
        Tone::Glass => vec![sine(1318.51, 0.1, 0.0, 0.5), sine(1975.53, 0.05, 0.05, 0.4)],
    }
}

/// The sound as a WAV file: mono, 16 bits.
fn wav(tone: Tone) -> Vec<u8> {
    let notes = notes(tone);
    let length = notes.iter().map(|note| note.delay + note.duration).fold(0.0, f32::max);
    let mut samples = vec![0.0f32; (length * RATE as f32) as usize];
    for note in &notes {
        let mut phase = 0.0f32;
        let start = (note.delay * RATE as f32) as usize;
        for (index, sample) in samples[start..].iter_mut().enumerate() {
            let done = index as f32 / RATE as f32 / note.duration;
            if done >= 1.0 {
                break;
            }
            let wave = if note.triangle { 1.0 - 4.0 * ((phase + 0.25).fract() - 0.5).abs() } else { (phase * std::f32::consts::TAU).sin() };
            *sample += wave * note.gain * (0.0001 / note.gain).powf(done);
            phase = (phase + note.from * (note.to / note.from).powf(done) / RATE as f32).fract();
        }
    }
    let size = samples.len() as u32 * 2;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]); // PCM, one channel
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(samples.iter().flat_map(|sample| ((sample * f32::from(i16::MAX)) as i16).to_le_bytes()));
    wav
}

/// Plays a sound without waiting for its end.
#[cfg(windows)]
pub fn play(tone: Tone, _dir: &Path) {
    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u8, module: *const u8, flags: u32) -> i32;
    }
    const NO_DEFAULT_SOUND: u32 = 0x2;
    const FROM_MEMORY: u32 = 0x4;
    std::thread::spawn(move || {
        let wav = wav(tone);
        // SAFETY: the data is a complete WAV file and outlives the call, which returns when the sound ends.
        unsafe { PlaySoundW(wav.as_ptr(), std::ptr::null(), NO_DEFAULT_SOUND | FROM_MEMORY) }
    });
}

/// Plays a sound without waiting for its end, with whichever player the system has.
#[cfg(not(windows))]
pub fn play(tone: Tone, dir: &Path) {
    let path = dir.join(format!("{tone:?}.wav"));
    std::thread::spawn(move || {
        if !path.exists() && std::fs::write(&path, wav(tone)).is_err() {
            return;
        }
        ["pw-play", "paplay", "aplay"].into_iter().any(|player| {
            let mut command = std::process::Command::new(player);
            command.arg(&path).stderr(std::process::Stdio::null()).status().is_ok_and(|status| status.success())
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sounds_are_valid_and_end_in_silence() {
        for tone in [Tone::Chime, Tone::Ping, Tone::Bell, Tone::Pop, Tone::Marimba, Tone::Glass] {
            let wav = wav(tone);
            assert_eq!(u32::from_le_bytes(wav[4..8].try_into().unwrap()) as usize, wav.len() - 8);
            assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize, wav.len() - 44);
            let samples: Vec<i16> = wav[44..].chunks(2).map(|pair| i16::from_le_bytes([pair[0], pair[1]])).collect();
            let peak = samples.iter().map(|sample| sample.unsigned_abs()).max().unwrap();
            assert!((1500..10_000).contains(&peak), "{tone:?}: {peak}");
            assert!(samples[samples.len() - 100..].iter().all(|sample| sample.abs() < 20), "{tone:?} clicks at the end");
        }
    }
}
