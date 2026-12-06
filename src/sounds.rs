//! Built-in synthesized sound effects (no audio files shipped), custom WAV support,
//! and per-app -> global -> built-in sound resolution.

use std::f32::consts::PI;
use std::path::Path;

use crate::config::{AppEntry, Config};

const RATE: u32 = 22_050;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SoundKind {
    Success = 0,
    Conflict = 1,
    Failure = 2,
}

impl SoundKind {
    pub fn index(self) -> usize {
        self as usize
    }
}

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    Square,
    Saw,
}

fn envelope(i: usize, n: usize) -> f32 {
    let attack = (RATE / 200) as usize; // 5 ms
    let release = (RATE / 50) as usize; // 20 ms
    let mut e = 1.0_f32;
    if i < attack {
        e = i as f32 / attack as f32;
    }
    let remaining = n.saturating_sub(i);
    if remaining < release {
        e = e.min(remaining as f32 / release as f32);
    }
    e
}

/// (frequency Hz, duration ms, waveform). Frequency 0 = silence.
fn render(segments: &[(f32, u32, Wave)]) -> Vec<i16> {
    let mut out = Vec::new();
    for &(hz, ms, wave) in segments {
        let n = (RATE as u64 * ms as u64 / 1000) as usize;
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            let phase = (hz * t).fract();
            let s = if hz <= 0.0 {
                0.0
            } else {
                match wave {
                    Wave::Sine => (2.0 * PI * hz * t).sin(),
                    Wave::Square => {
                        if phase < 0.5 {
                            0.6
                        } else {
                            -0.6
                        }
                    }
                    Wave::Saw => 2.0 * phase - 1.0,
                }
            };
            out.push((s * envelope(i, n) * 0.35 * i16::MAX as f32) as i16);
        }
    }
    out
}

fn wav_bytes(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes()); // PCM chunk size
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&RATE.to_le_bytes());
    b.extend_from_slice(&(RATE * 2).to_le_bytes()); // byte rate
    b.extend_from_slice(&2u16.to_le_bytes()); // block align
    b.extend_from_slice(&16u16.to_le_bytes()); // bits per sample
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

/// Generate the built-in sound for an event as an in-memory WAV file.
pub fn synth(kind: SoundKind) -> Vec<u8> {
    let samples = match kind {
        // Quick rising major arpeggio: C5 E5 G5
        SoundKind::Success => render(&[
            (523.25, 70, Wave::Sine),
            (659.25, 70, Wave::Sine),
            (783.99, 130, Wave::Sine),
        ]),
        // Two short low buzzes
        SoundKind::Conflict => render(&[
            (180.0, 90, Wave::Square),
            (0.0, 50, Wave::Sine),
            (180.0, 90, Wave::Square),
        ]),
        // Falling "womp"
        SoundKind::Failure => render(&[
            (392.0, 140, Wave::Saw),
            (329.63, 140, Wave::Saw),
            (261.63, 260, Wave::Saw),
        ]),
    };
    wav_bytes(&samples)
}

/// Which custom file (if any) applies: the app's own (when overriding), else the global one.
pub fn resolve<'a>(cfg: &'a Config, app: Option<&'a AppEntry>, kind: SoundKind) -> Option<&'a str> {
    if let Some(a) = app {
        if a.override_sounds {
            if let Some(p) = a.sounds.get(kind.index()) {
                return Some(p);
            }
        }
    }
    cfg.sounds.get(kind.index())
}

/// Copy a user-chosen WAV into Summon's config folder so it keeps working if the
/// original is moved. Returns the new path.
pub fn import_custom(src: &str) -> Result<String, String> {
    let src_path = Path::new(src);
    let ext_ok = src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("wav"))
        .unwrap_or(false);
    if !ext_ok {
        return Err("Only .wav files are supported for custom sounds.".into());
    }
    let dir = crate::config::config_dir().join("sounds");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stem = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sound");
    let dest = dir.join(format!("{}-{:x}.wav", stem, crate::config::new_id() & 0xffff));
    std::fs::copy(src_path, &dest).map_err(|e| e.to_string())?;
    Ok(dest.to_string_lossy().into_owned())
}

#[cfg(windows)]
mod player {
    use super::*;
    use crate::winutil::wide;
    use std::sync::OnceLock;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_MEMORY, SND_NODEFAULT};

    // The buffers must outlive asynchronous playback, so keep them for the whole process.
    fn bank() -> &'static [Vec<u8>; 3] {
        static BANK: OnceLock<[Vec<u8>; 3]> = OnceLock::new();
        BANK.get_or_init(|| {
            [
                synth(SoundKind::Success),
                synth(SoundKind::Conflict),
                synth(SoundKind::Failure),
            ]
        })
    }

    pub fn play_builtin(kind: SoundKind) {
        let buf = &bank()[kind.index()];
        unsafe {
            PlaySoundW(
                buf.as_ptr() as *const u16,
                std::ptr::null_mut(),
                SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }

    pub fn play_file(path: &str) -> bool {
        let w = wide(path);
        unsafe { PlaySoundW(w.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_ASYNC | SND_NODEFAULT) != 0 }
    }
}

/// Play the sound for an event, honoring the sounds-enabled switch and overrides.
#[cfg(windows)]
pub fn play(cfg: &Config, app: Option<&AppEntry>, kind: SoundKind) {
    if !cfg.sounds_enabled {
        return;
    }
    match resolve(cfg, app, kind) {
        Some(p) if Path::new(p).exists() => {
            if !player::play_file(p) {
                player::play_builtin(kind);
            }
        }
        _ => player::play_builtin(kind),
    }
}

/// Preview a specific file right now (used after picking one in settings).
#[cfg(windows)]
pub fn preview_file(path: &str) {
    let _ = player::play_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_is_well_formed() {
        for k in [SoundKind::Success, SoundKind::Conflict, SoundKind::Failure] {
            let w = synth(k);
            assert_eq!(&w[0..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
            let data_len = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
            assert_eq!(w.len(), 44 + data_len);
            assert!(data_len > 1000);
            // not silent
            assert!(w[44..].chunks(2).any(|c| c != [0, 0]));
        }
    }

    #[test]
    fn resolve_order() {
        let mut cfg = Config::default();
        cfg.sounds.success = Some("global.wav".into());
        let mut app = AppEntry::default();
        app.sounds.success = Some("app.wav".into());

        // App sounds are ignored until the override switch is on.
        assert_eq!(resolve(&cfg, Some(&app), SoundKind::Success), Some("global.wav"));
        app.override_sounds = true;
        assert_eq!(resolve(&cfg, Some(&app), SoundKind::Success), Some("app.wav"));
        // Override on but no app file for this event -> fall back to global, then built-in.
        assert_eq!(resolve(&cfg, Some(&app), SoundKind::Failure), None);
        cfg.sounds.failure = Some("g-fail.wav".into());
        assert_eq!(resolve(&cfg, Some(&app), SoundKind::Failure), Some("g-fail.wav"));
    }

    #[test]
    fn rejects_non_wav() {
        assert!(import_custom("song.mp3").is_err());
    }
}
