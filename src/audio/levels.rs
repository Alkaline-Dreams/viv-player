//! Volume changes that have to be smooth, done sample by sample: each song's
//! loudness correction, and fading in and out for crossfades.

use std::{
    f32::consts::FRAC_PI_2,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::Relaxed},
    },
    time::Duration,
};

use rodio::{ChannelCount, Sample, SampleRate, Source, source::SeekError};

use crate::audio::spectrum::Tap;

/// How quickly a changed loudness correction settles, in seconds.
const GLIDE_SECS: f32 = 0.5;

/// The controls for one playing song, shared with the audio thread.
pub struct Levels {
    gain: AtomicU32,
    /// Seconds to fade out over; 0 while the song isn't fading out.
    fade_out: AtomicU32,
    /// What the song sounds like right now, whatever the volume is set to.
    pub tap: Tap,
}

impl Levels {
    pub fn new(gain: f32) -> Arc<Self> {
        Arc::new(Self {
            gain: AtomicU32::new(gain.to_bits()),
            fade_out: AtomicU32::new(0),
            tap: Tap::new(),
        })
    }

    /// Glide to a new loudness correction.
    pub fn set_gain(&self, gain: f32) {
        self.gain.store(gain.to_bits(), Relaxed);
    }

    /// Fade to silence, then end the song.
    pub fn fade_out(&self, over: Duration) {
        self.fade_out
            .store(over.as_secs_f32().max(0.01).to_bits(), Relaxed);
    }
}

/// A song with [`Levels`] applied.
pub struct Leveled<S> {
    song: S,
    levels: Arc<Levels>,
    gain: f32,
    fade_in_secs: f32,
    /// How far in the song has faded, 0 to 1.
    fade: f32,
    /// What this frame's samples are multiplied by.
    amp: f32,
    /// Samples left in this frame, so every channel gets the same level.
    frame_left: u16,
    /// The samples added up for the next one in the tap, and how many.
    heard: (f32, u32),
}

impl<S: Source> Leveled<S> {
    pub fn new(song: S, levels: Arc<Levels>, fade_in: Duration) -> Self {
        Self {
            gain: f32::from_bits(levels.gain.load(Relaxed)),
            song,
            levels,
            fade_in_secs: fade_in.as_secs_f32(),
            fade: if fade_in.is_zero() { 1. } else { 0. },
            amp: 0.,
            frame_left: 0,
            heard: (0., 0),
        }
    }

    /// Work out the next frame's level. False once the song has faded out.
    fn next_frame(&mut self) -> bool {
        let rate = self.song.sample_rate().get() as f32;
        let target = f32::from_bits(self.levels.gain.load(Relaxed));
        self.gain += (target - self.gain) / (GLIDE_SECS * 0.25 * rate);

        let fade_out = f32::from_bits(self.levels.fade_out.load(Relaxed));
        if fade_out > 0. {
            self.fade -= 1. / (fade_out * rate);
            if self.fade <= 0. {
                return false;
            }
        } else if self.fade < 1. {
            self.fade = (self.fade + 1. / (self.fade_in_secs * rate)).min(1.);
        }
        // A quarter sine keeps the overall loudness steady while one song
        // fades out under another. Two straight lines would dip in the middle.
        let curve = if self.fade < 1. {
            (self.fade * FRAC_PI_2).sin()
        } else {
            1.
        };
        self.amp = self.gain * curve;
        true
    }

    /// Leave the average of every channel in the tap.
    fn hear(&mut self, sample: Sample) {
        self.heard.0 += sample;
        self.heard.1 += 1;
        if self.frame_left > 0 {
            return;
        }
        let rate = self.song.sample_rate().get();
        let thinning = Tap::thinning(rate);
        if self.heard.1 >= thinning * u32::from(self.song.channels().get()) {
            let (sum, count) = std::mem::take(&mut self.heard);
            self.levels.tap.push(sum / count as f32, rate / thinning);
        }
    }
}

impl<S: Source> Iterator for Leveled<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if self.frame_left == 0 {
            if !self.next_frame() {
                return None;
            }
            self.frame_left = self.song.channels().get();
        }
        self.frame_left -= 1;
        let sample = self.song.next()? * self.amp;
        self.hear(sample);
        Some(sample)
    }
}

impl<S: Source> Source for Leveled<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.song.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.song.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.song.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.song.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        self.song.try_seek(pos)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    const RATE: u32 = 1000;

    /// `secs` of stereo full-scale samples.
    fn ones(secs: usize) -> SamplesBuffer {
        SamplesBuffer::new(
            ChannelCount::new(2).unwrap(),
            SampleRate::new(RATE).unwrap(),
            vec![1.; secs * RATE as usize * 2],
        )
    }

    #[test]
    fn a_known_gain_applies_from_the_first_sample() {
        let out: Vec<f32> = Leveled::new(ones(1), Levels::new(0.5), Duration::ZERO).collect();
        assert_eq!(out.len(), 2000);
        assert!(out.iter().all(|s| (s - 0.5).abs() < 1e-4));
    }

    #[test]
    fn a_changed_gain_glides_without_a_jump() {
        let levels = Levels::new(1.);
        let song = Leveled::new(ones(2), levels.clone(), Duration::ZERO);
        levels.set_gain(0.25);
        let out: Vec<f32> = song.collect();
        assert!(out[0] > 0.98);
        assert!(out.windows(2).all(|w| (w[1] - w[0]).abs() < 0.01));
        assert!((out[out.len() - 1] - 0.25).abs() < 0.01);
    }

    #[test]
    fn crossfading_songs_keep_a_steady_loudness() {
        let second = Duration::from_secs(1);
        let levels = Levels::new(1.);
        levels.fade_out(second);
        let leaving: Vec<f32> = Leveled::new(ones(5), levels, Duration::ZERO).collect();
        let arriving: Vec<f32> = Leveled::new(ones(5), Levels::new(1.), second).collect();

        // The song that faded out ends there, however much of it was left.
        assert!(leaving.len().abs_diff(2000) <= 4, "{}", leaving.len());
        assert_eq!(arriving.len(), 10_000);
        assert!(arriving[0] < 0.01 && (arriving[2100] - 1.).abs() < 1e-4);
        for (a, b) in leaving.iter().zip(&arriving) {
            assert!((a * a + b * b - 1.).abs() < 0.01, "{a} {b}");
        }
        // Both channels always get the same level.
        assert!(arriving.chunks(2).all(|f| f[0] == f[1]));
    }

    #[test]
    fn fading_out_partway_through_a_fade_in_starts_from_there() {
        let levels = Levels::new(1.);
        let mut song = Leveled::new(ones(5), levels.clone(), Duration::from_secs(2));
        let before = song.by_ref().take(1000).last().unwrap();
        levels.fade_out(Duration::from_secs(1));
        let after = song.next().unwrap();
        assert!((before - after).abs() < 0.01, "{before} {after}");
    }
}
