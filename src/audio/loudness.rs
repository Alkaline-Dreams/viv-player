//! How loud a song is, and how much to turn it up or down so every song
//! plays at about the same level.
//!
//! Songs are measured with EBU R128, the standard streaming services use.
//! It goes by how loud music sounds rather than by its highest peak.

use std::{
    fs::File,
    io::{BufReader, Cursor, Read, Seek},
    path::Path,
};

use anyhow::{Context as _, Result};
use ebur128::{EbuR128, Mode};
use rodio::{Decoder, Source};
use serde::{Deserialize, Serialize};

/// How loud every song is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoudnessLevel {
    Low,
    #[default]
    Normal,
    High,
}

impl LoudnessLevel {
    pub const ALL: [LoudnessLevel; 3] = [
        LoudnessLevel::Low,
        LoudnessLevel::Normal,
        LoudnessLevel::High,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LoudnessLevel::Low => "Low",
            LoudnessLevel::Normal => "Normal",
            LoudnessLevel::High => "High",
        }
    }

    /// The level every song is brought to. The same three that Spotify has.
    fn target_lufs(self) -> f32 {
        match self {
            LoudnessLevel::Low => -19.,
            LoudnessLevel::Normal => -14.,
            LoudnessLevel::High => -11.,
        }
    }

    /// What to play a song at until it has been measured.
    pub fn unmeasured_gain(self) -> f32 {
        db_to_gain(self.target_lufs() - TYPICAL_LUFS)
    }
}

/// About how loud most modern music is, so the correction that follows once a
/// song is measured is small.
const TYPICAL_LUFS: f32 = -9.;
/// Quiet songs are only turned up until their peak reaches this, so they
/// never distort.
const PEAK_CEILING_DB: f32 = -1.;
const MAX_BOOST_DB: f32 = 12.;
const MAX_CUT_DB: f32 = -24.;

/// Files up to this size are read in one go, so they aren't held open while
/// they're measured; larger lossless files stream from disk to avoid RAM spikes.
const READ_WHOLE_LIMIT: u64 = 24 * 1024 * 1024;

/// A song's measured loudness, kept in `library.json` as whole numbers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loudness {
    /// `(mtime, size)` of the file that was measured.
    pub stamp: (u64, u64),
    /// Hundredths of a LUFS. `None` for silence and files that can't be read.
    pub lufs_x100: Option<i32>,
    /// Highest sample in hundredths of a dB, where 0 is full scale.
    pub peak_db_x100: i32,
}

impl Loudness {
    /// What to multiply the song's samples by to play it at `level`.
    pub fn gain(&self, level: LoudnessLevel) -> f32 {
        let Some(lufs) = self.lufs_x100 else {
            return 1.;
        };
        let wanted = level.target_lufs() - lufs as f32 / 100.;
        let headroom = PEAK_CEILING_DB - self.peak_db_x100 as f32 / 100.;
        let db = if wanted > 0. {
            wanted.min(headroom.max(0.))
        } else {
            wanted
        };
        db_to_gain(db.clamp(MAX_CUT_DB, MAX_BOOST_DB))
    }
}

fn db_to_gain(db: f32) -> f32 {
    10_f32.powf(db / 20.)
}

/// Decode a whole song and measure it. Slow: use a background thread.
pub fn measure(path: &Path, stamp: (u64, u64)) -> Result<Loudness> {
    let levels = if stamp.1 <= READ_WHOLE_LIMIT {
        measure_source(Decoder::try_from(Cursor::new(std::fs::read(path)?))?)
    } else {
        measure_source(Decoder::try_from(BufReader::new(File::open(path)?))?)
    };
    let (lufs, peak) = levels.with_context(|| format!("could not measure {}", path.display()))?;
    Ok(Loudness {
        stamp,
        lufs_x100: lufs.is_finite().then_some((lufs * 100.).round() as i32),
        peak_db_x100: (20. * peak.max(1e-6).log10() * 100.).round() as i32,
    })
}

/// Loudness in LUFS (minus infinity for silence) and the highest sample.
fn measure_source<R: Read + Seek + Send + Sync + 'static>(
    mut song: Decoder<R>,
) -> Result<(f64, f64)> {
    let channels = u32::from(song.channels().get());
    let rate = song.sample_rate().get();
    let mut meter = EbuR128::new(
        channels,
        rate,
        Mode::I | Mode::SAMPLE_PEAK | Mode::HISTOGRAM,
    )?;
    let chunk = (channels * rate) as usize;
    let mut samples = Vec::with_capacity(chunk);
    loop {
        samples.clear();
        samples.extend(song.by_ref().take(chunk));
        let whole = samples.len() - samples.len() % channels as usize;
        if whole == 0 {
            break;
        }
        meter.add_frames_f32(&samples[..whole])?;
    }
    let mut peak = 0_f64;
    for channel in 0..channels {
        peak = peak.max(meter.sample_peak(channel)?);
    }
    Ok((meter.loudness_global()?, peak))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL: LoudnessLevel = LoudnessLevel::Normal;

    fn song(lufs: f32, peak_db: f32) -> Loudness {
        Loudness {
            stamp: (0, 0),
            lufs_x100: Some((lufs * 100.) as i32),
            peak_db_x100: (peak_db * 100.) as i32,
        }
    }

    fn db(gain: f32) -> f32 {
        20. * gain.log10()
    }

    /// A 16-bit stereo WAV of a 1 kHz tone.
    fn tone_wav(amplitude: f32, seconds: u32) -> Vec<u8> {
        let rate = 48_000_u32;
        let bytes = rate * seconds * 4;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + bytes).to_le_bytes());
        wav.extend(b"WAVEfmt ");
        wav.extend(16_u32.to_le_bytes());
        wav.extend(1_u16.to_le_bytes());
        wav.extend(2_u16.to_le_bytes());
        wav.extend(rate.to_le_bytes());
        wav.extend((rate * 4).to_le_bytes());
        wav.extend(4_u16.to_le_bytes());
        wav.extend(16_u16.to_le_bytes());
        wav.extend(b"data");
        wav.extend(bytes.to_le_bytes());
        for i in 0..rate * seconds {
            let t = i as f32 / rate as f32;
            let s = (t * 1000. * std::f32::consts::TAU).sin() * amplitude;
            let s = (s * 32767.) as i16;
            wav.extend(s.to_le_bytes());
            wav.extend(s.to_le_bytes());
        }
        wav
    }

    fn measure_tone(amplitude: f32) -> (f64, f64) {
        measure_source(Decoder::try_from(Cursor::new(tone_wav(amplitude, 3))).unwrap()).unwrap()
    }

    #[test]
    fn loud_songs_are_turned_down_to_the_target() {
        assert!((db(song(-8., 0.).gain(NORMAL)) + 6.).abs() < 0.01);
    }

    #[test]
    fn quiet_songs_are_turned_up_only_as_far_as_their_peak_allows() {
        // Plenty of room: the full 6 dB.
        assert!((db(song(-20., -10.).gain(NORMAL)) - 6.).abs() < 0.01);
        // Peak at -3 dB: only 2 dB before it would distort.
        assert!((db(song(-20., -3.).gain(NORMAL)) - 2.).abs() < 0.01);
        // Already at full scale: left alone rather than turned down.
        assert!(db(song(-20., 0.).gain(NORMAL)).abs() < 0.01);
    }

    #[test]
    fn each_level_has_its_own_target() {
        let gains = LoudnessLevel::ALL.map(|level| db(song(-8., 0.).gain(level)));
        for (gain, wanted) in gains.into_iter().zip([-11., -6., -3.]) {
            assert!((gain - wanted).abs() < 0.01, "{gain} {wanted}");
        }
        // A typical song doesn't change once it has been measured.
        for level in LoudnessLevel::ALL {
            let measured = song(TYPICAL_LUFS, 0.).gain(level);
            assert!((level.unmeasured_gain() - measured).abs() < 1e-4);
        }
    }

    #[test]
    fn silence_and_unreadable_songs_are_left_alone() {
        assert_eq!(Loudness::default().gain(NORMAL), 1.);
        assert!(measure_tone(0.).0.is_infinite());
    }

    #[test]
    fn measures_a_reference_tone() {
        // By definition a stereo 1 kHz tone at -20 dBFS reads -20 LUFS.
        let (lufs, peak) = measure_tone(0.1);
        assert!((lufs + 20.).abs() < 0.2, "{lufs}");
        assert!((peak - 0.1).abs() < 0.001, "{peak}");
        // Half the amplitude is 6 dB quieter.
        assert!((lufs - measure_tone(0.05).0 - 6.02).abs() < 0.1);
    }
}
