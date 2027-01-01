//! The sound that confirms a mark. It is made here, so there is no file and
//! no license to care about.

use std::f32::consts::TAU;
use std::sync::OnceLock;

const RATE: u32 = 44_100;
/// Two notes that go up: frequency, and when each begins, in seconds.
const NOTES: [(f32, f32); 2] = [(784.0, 0.0), (1175.0, 0.075)];
const LENGTH: f32 = 0.24;

/// Does not wait until it is over.
pub fn confirm() {
    static SOUND: OnceLock<Vec<u8>> = OnceLock::new();
    if !cfg!(test) {
        play(SOUND.get_or_init(wave));
    }
}

/// A WAV file with one channel of 16 bits.
fn wave() -> Vec<u8> {
    let count = (LENGTH * RATE as f32) as u32;
    let size = count * 2;
    let mut file = Vec::with_capacity(44 + size as usize);
    file.extend(b"RIFF");
    file.extend((36 + size).to_le_bytes());
    file.extend(b"WAVEfmt ");
    file.extend(16u32.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(1u16.to_le_bytes());
    file.extend(RATE.to_le_bytes());
    file.extend((RATE * 2).to_le_bytes());
    file.extend(2u16.to_le_bytes());
    file.extend(16u16.to_le_bytes());
    file.extend(b"data");
    file.extend(size.to_le_bytes());
    for i in 0..count {
        let time = i as f32 / RATE as f32;
        let level: f32 = NOTES
            .iter()
            .map(|(pitch, start)| {
                let since = time - start;
                // Starts softly, as a sudden one clicks, and fades out.
                let shape = (since / 0.004).clamp(0.0, 1.0) * (-since * 22.0).exp();
                (since * pitch * TAU).sin() * shape
            })
            .sum();
        let end = ((LENGTH - time) / 0.01).min(1.0);
        let sample = level * end * 0.4 * f32::from(i16::MAX);
        file.extend((sample as i16).to_le_bytes());
    }
    file
}

#[cfg(windows)]
fn play(sound: &'static [u8]) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    let flags = SND_MEMORY | SND_ASYNC | SND_NODEFAULT;
    // SAFETY: with SND_MEMORY the name is a sound in memory, and this one is
    // never freed.
    unsafe { PlaySoundW(sound.as_ptr().cast(), std::ptr::null_mut(), flags) };
}

/// With whatever the sound system of the desktop comes with, instead of
/// needing a library for it.
#[cfg(target_os = "linux")]
fn play(sound: &'static [u8]) {
    use std::process::{Command, Stdio};
    std::thread::spawn(move || {
        let Some(path) = crate::recordings::data_dir().map(|dir| dir.join("mark.wav")) else {
            return;
        };
        let there = std::fs::metadata(&path).is_ok_and(|file| file.len() == sound.len() as u64);
        if !there && std::fs::write(&path, sound).is_err() {
            return;
        }
        for player in ["pw-play", "paplay", "aplay"] {
            let mut command = Command::new(player);
            command.arg(&path).stdin(Stdio::null());
            command.stdout(Stdio::null()).stderr(Stdio::null());
            if command.status().is_ok_and(|status| status.success()) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_short_and_not_too_loud() {
        let file = wave();
        assert_eq!(file.len(), 44 + 2 * (LENGTH * RATE as f32) as usize);
        let mut samples = file[44..]
            .chunks(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]]));
        let loudest = samples.clone().map(i16::unsigned_abs).max().unwrap();
        assert!((8_000..24_000).contains(&loudest), "{loudest}");
        assert!(samples.next_back().unwrap().abs() < 100);
    }
}
