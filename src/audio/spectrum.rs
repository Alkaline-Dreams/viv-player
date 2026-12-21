//! How strong the bass, the treble and everything between are right now, for
//! visuals that move with the music.
//!
//! The audio thread leaves the latest samples in a [`Tap`], and a [`Spectrum`]
//! turns them into a few calm levels on the thread that draws.

use std::{
    f32::consts::{PI, TAU},
    sync::{
        LazyLock,
        atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed},
    },
    time::Instant,
};

/// Levels from bass to treble.
pub const BANDS: usize = 8;
/// What they cover, in Hz.
const LOWEST: f32 = 40.;
const HIGHEST: f32 = 12_000.;
/// Samples looked at together, about a twentieth of a second.
const WINDOW: usize = 2048;
/// Songs with more samples a second than twice this are thinned out to it.
const ENOUGH_RATE: u32 = 44_100;
/// This many decibels under its recent loudest, a band counts as silent.
const RANGE_DB: f32 = 26.;
/// And it never counts anything quieter than this as loud.
const QUIET_DB: f32 = -55.;
/// How quickly the recent loudest is forgotten, in decibels a second.
const FORGET_DB: f32 = 1.5;
/// Seconds a level takes to rise and to sink. Slow enough not to flicker.
const RISE_SECS: f32 = 0.07;
const SINK_SECS: f32 = 0.38;

/// Precomputed constants for the 2048-point FFT so `Spectrum::listen` does
/// zero heap allocations and zero trig calls on the UI thread.
struct FftTables {
    hann: Box<[f32; WINDOW]>,
    bit_rev: Vec<(usize, usize)>,
    twiddles: Vec<Vec<(f32, f32)>>,
    band_hz: [f32; BANDS + 1],
}

static FFT_TABLES: LazyLock<FftTables> = LazyLock::new(|| {
    let hann = Box::new(std::array::from_fn(|i| {
        0.5 - 0.5 * (TAU * i as f32 / WINDOW as f32).cos()
    }));
    let shift = usize::BITS - WINDOW.trailing_zeros();
    let mut bit_rev = Vec::new();
    for i in 0..WINDOW {
        let j = i.reverse_bits() >> shift;
        if i < j {
            bit_rev.push((i, j));
        }
    }
    let mut twiddles = Vec::new();
    let mut half = 1;
    while half < WINDOW {
        let stage: Vec<(f32, f32)> = (0..half)
            .map(|k| {
                let (sin, cos) = (-PI * k as f32 / half as f32).sin_cos();
                (cos, sin)
            })
            .collect();
        twiddles.push(stage);
        half *= 2;
    }
    let band_hz =
        std::array::from_fn(|band| LOWEST * (HIGHEST / LOWEST).powf(band as f32 / BANDS as f32));
    FftTables {
        hann,
        bit_rev,
        twiddles,
        band_hz,
    }
});

/// The last moment of a song, written by the audio thread. A sample being
/// replaced while it's read does no harm.
pub struct Tap {
    samples: Box<[AtomicU32]>,
    next: AtomicUsize,
    rate: AtomicU32,
}

impl Tap {
    pub(super) fn new() -> Self {
        Self {
            samples: (0..WINDOW).map(|_| AtomicU32::new(0)).collect(),
            next: AtomicUsize::new(0),
            rate: AtomicU32::new(0),
        }
    }

    /// How many frames of a song to average into each sample.
    pub(super) fn thinning(rate: u32) -> u32 {
        (rate / ENOUGH_RATE).max(1)
    }

    /// `rate` is how many of these there are a second.
    pub(super) fn push(&self, sample: f32, rate: u32) {
        let at = self.next.load(Relaxed);
        self.samples[at % WINDOW].store(sample.to_bits(), Relaxed);
        self.next.store(at.wrapping_add(1), Relaxed);
        self.rate.store(rate, Relaxed);
    }
}

pub struct Spectrum {
    levels: [f32; BANDS],
    /// The loudest each band has been lately, in decibels.
    loudest: [f32; BANDS],
    last: Option<Instant>,
    /// Reusable FFT scratch buffer (avoids allocating 16 KB every frame).
    scratch: Vec<(f32, f32)>,
}

impl Default for Spectrum {
    fn default() -> Self {
        Self {
            levels: [0.; BANDS],
            loudest: [QUIET_DB; BANDS],
            last: None,
            scratch: Vec::new(),
        }
    }
}

impl Spectrum {
    /// The levels now, each from 0 to 1. They sink to 0 without a song.
    pub fn listen(&mut self, tap: Option<&Tap>) -> [f32; BANDS] {
        let now = Instant::now();
        let dt = self.last.replace(now).map_or(0., |last| {
            now.saturating_duration_since(last).as_secs_f32().min(0.2)
        });
        let heard = tap.and_then(|tap| loudness_into(tap, &mut self.scratch));
        self.step(heard, dt);
        self.levels
    }

    fn step(&mut self, heard: Option<[f32; BANDS]>, dt: f32) {
        for (i, level) in self.levels.iter_mut().enumerate() {
            let target = heard.map_or(0., |db| {
                let loudest = &mut self.loudest[i];
                *loudest = (*loudest - FORGET_DB * dt).max(db[i]).max(QUIET_DB);
                let near = 1. + (db[i] - *loudest) / RANGE_DB;
                near.clamp(0., 1.).powf(1.6)
            });
            let secs = if target > *level {
                RISE_SECS
            } else {
                SINK_SECS
            };
            *level += (target - *level) * (1. - (-dt / secs).exp());
        }
    }
}

/// How loud each band is, in decibels, reusing `wave` as scratch memory.
fn loudness_into(tap: &Tap, wave: &mut Vec<(f32, f32)>) -> Option<[f32; BANDS]> {
    let rate = tap.rate.load(Relaxed);
    if rate == 0 {
        return None;
    }
    let tables = &*FFT_TABLES;
    let oldest = tap.next.load(Relaxed);
    wave.clear();
    wave.reserve(WINDOW.saturating_sub(wave.capacity()));
    for (i, &fade) in tables.hann.iter().enumerate() {
        let sample = f32::from_bits(tap.samples[oldest.wrapping_add(i) % WINDOW].load(Relaxed));
        // Fading both ends keeps a cut-off tone from leaking everywhere.
        wave.push((sample * fade, 0.));
    }
    fft(wave, tables);

    let bin_scale = WINDOW as f32 / rate as f32;
    let edge = |band: usize| {
        ((tables.band_hz[band] * bin_scale).round() as usize).clamp(1, WINDOW / 2 - 1)
    };
    let scale = 4. / WINDOW as f32;
    let scale_sq = scale * scale;
    Some(std::array::from_fn(|band| {
        let from = edge(band);
        let to = edge(band + 1).max(from + 1);
        let power: f32 = wave[from..to]
            .iter()
            .map(|(re, im)| re * re + im * im)
            .sum();
        10. * (power * scale_sq).max(1e-12).log10()
    }))
}

#[cfg(test)]
fn loudness(tap: &Tap) -> Option<[f32; BANDS]> {
    let mut scratch = Vec::new();
    loudness_into(tap, &mut scratch)
}

/// Split a wave into the tones it is made of (`wave.len() == WINDOW`).
fn fft(wave: &mut [(f32, f32)], tables: &FftTables) {
    for &(i, j) in &tables.bit_rev {
        wave.swap(i, j);
    }
    for turns in &tables.twiddles {
        let half = turns.len();
        for chunk in wave.chunks_exact_mut(half * 2) {
            let (low, high) = chunk.split_at_mut(half);
            for ((a, b), &(cos, sin)) in low.iter_mut().zip(high).zip(turns) {
                let turned = (b.0 * cos - b.1 * sin, b.0 * sin + b.1 * cos);
                *b = (a.0 - turned.0, a.1 - turned.1);
                *a = (a.0 + turned.0, a.1 + turned.1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, loud: f32) -> Tap {
        let tap = Tap::new();
        for i in 0..WINDOW * 2 {
            tap.push(loud * (TAU * hz * i as f32 / 44_100.).sin(), 44_100);
        }
        tap
    }

    fn loudest(db: [f32; BANDS]) -> usize {
        (0..BANDS).max_by(|&a, &b| db[a].total_cmp(&db[b])).unwrap()
    }

    #[test]
    fn tones_land_in_their_own_band() {
        for (hz, band) in [(55., 0), (500., 3), (9000., 7)] {
            let db = loudness(&tone(hz, 1.)).unwrap();
            assert_eq!(loudest(db), band, "{hz} Hz gave {db:?}");
            assert!((-3.0..3.).contains(&db[band]), "{db:?}");
        }
    }

    #[test]
    fn levels_rise_with_the_music_and_sink_without_it() {
        let mut spectrum = Spectrum::default();
        let heard = loudness(&tone(55., 0.5));
        for _ in 0..30 {
            spectrum.step(heard, 1. / 30.);
        }
        assert!(spectrum.levels[0] > 0.9 && spectrum.levels[5] < 0.05);
        let before = spectrum.levels[0];
        spectrum.step(None, 1. / 30.);
        assert!(spectrum.levels[0] > before * 0.85, "it fell at once");
        for _ in 0..90 {
            spectrum.step(None, 1. / 30.);
        }
        assert!(spectrum.levels[0] < 0.01);
    }

    #[test]
    fn quiet_songs_move_it_as_much_as_loud_ones_but_silence_does_not() {
        let after_a_second = |tap: &Tap| {
            let mut spectrum = Spectrum::default();
            for _ in 0..30 {
                spectrum.step(loudness(tap), 1. / 30.);
            }
            spectrum.levels[3]
        };
        assert!(
            (after_a_second(&tone(500., 1.)) - after_a_second(&tone(500., 0.05))).abs() < 0.01
        );
        assert!(after_a_second(&tone(500., 0.)) < 0.01);
        assert!(loudness(&Tap::new()).is_none());
    }
}
