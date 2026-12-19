//! Real-time 10-band biquad equalizer (Direct Form II Transposed).
//!
//! Uses Robert Bristow-Johnson's Audio EQ Cookbook formulas: low shelf at
//! 32 Hz, peaking filters across 64 Hz–8 kHz, and high shelf at 16 kHz.
//! Band gains are shared lock-free via atomics so Settings sliders update the
//! audio thread immediately without interrupting playback.

use std::{
    f32::consts::TAU,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};

use rodio::{ChannelCount, Sample, SampleRate, Source, source::SeekError};

pub const EQ_BANDS: usize = 10;
pub const EQ_MIN_DB: f32 = -12.;
pub const EQ_MAX_DB: f32 = 12.;

pub const EQ_FREQS: [f32; EQ_BANDS] = [
    32., 64., 125., 250., 500., 1_000., 2_000., 4_000., 8_000., 16_000.,
];

pub const EQ_LABELS: [&str; EQ_BANDS] = [
    "32", "64", "125", "250", "500", "1K", "2K", "4K", "8K", "16K",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EqPreset {
    Flat,
    BassBoost,
    Vocal,
    Rock,
    Electronic,
    Acoustic,
    LateNight,
}

impl EqPreset {
    pub const ALL: [Self; 7] = [
        Self::Flat,
        Self::BassBoost,
        Self::Vocal,
        Self::Rock,
        Self::Electronic,
        Self::Acoustic,
        Self::LateNight,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::BassBoost => "Bass",
            Self::Vocal => "Vocal",
            Self::Rock => "Rock",
            Self::Electronic => "Electronic",
            Self::Acoustic => "Acoustic",
            Self::LateNight => "Late Night",
        }
    }

    pub const fn bands(self) -> [f32; EQ_BANDS] {
        match self {
            Self::Flat => [0., 0., 0., 0., 0., 0., 0., 0., 0., 0.],
            Self::BassBoost => [5., 4.5, 3.5, 2., 0.5, 0., 0., 0., 0., 0.],
            Self::Vocal => [-2., -1.5, -0.5, 1.5, 3.5, 4., 3., 1.5, 0., -1.],
            Self::Rock => [4., 3., 1.5, -0.5, -1., 0.5, 2.5, 3.5, 3.5, 3.],
            Self::Electronic => [4.5, 3.5, 1.5, 0., -1.5, 1., 1.5, 3., 4., 4.5],
            Self::Acoustic => [2.5, 2., 1., 1., 1.5, 1., 2., 2.5, 2., 1.5],
            Self::LateNight => [3., 2., 0.5, -1., -1.5, -1., 0., 1., 2., 2.5],
        }
    }

    /// Match a preset if the current bands are within 0.1 dB of it.
    pub fn matching(bands: &[f32; EQ_BANDS]) -> Option<Self> {
        Self::ALL.into_iter().find(|p| {
            p.bands()
                .iter()
                .zip(bands)
                .all(|(a, b)| (a - b).abs() < 0.1)
        })
    }
}

/// Lock-free EQ parameters shared between UI and audio threads.
pub struct EqParams {
    enabled: AtomicBool,
    bands_db: [AtomicU32; EQ_BANDS],
    version: AtomicU64,
}

impl EqParams {
    pub fn new(enabled: bool, bands: [f32; EQ_BANDS]) -> Arc<Self> {
        Arc::new(Self {
            enabled: AtomicBool::new(enabled),
            bands_db: bands.map(|db| AtomicU32::new(db.clamp(EQ_MIN_DB, EQ_MAX_DB).to_bits())),
            version: AtomicU64::new(1),
        })
    }

    pub fn update(&self, enabled: bool, bands: [f32; EQ_BANDS]) {
        self.enabled.store(enabled, Relaxed);
        for (slot, db) in self.bands_db.iter().zip(bands) {
            slot.store(db.clamp(EQ_MIN_DB, EQ_MAX_DB).to_bits(), Relaxed);
        }
        self.version.fetch_add(1, Relaxed);
    }

    fn snapshot(&self) -> (bool, [f32; EQ_BANDS], u64) {
        let ver = self.version.load(Relaxed);
        let enabled = self.enabled.load(Relaxed);
        let bands = std::array::from_fn(|i| f32::from_bits(self.bands_db[i].load(Relaxed)));
        (enabled, bands, ver)
    }
}

/// Normalized biquad coefficients (`a0 = 1`).
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    active: bool,
}

impl Biquad {
    const IDENTITY: Self = Self {
        b0: 1.,
        b1: 0.,
        b2: 0.,
        a1: 0.,
        a2: 0.,
        active: false,
    };

    fn from_band(ix: usize, gain_db: f32, sample_rate: f32) -> Self {
        if gain_db.abs() < 0.05 || sample_rate <= 0. {
            return Self::IDENTITY;
        }
        let freq = EQ_FREQS[ix];
        // Keep well below Nyquist so the filter stays unconditionally stable.
        if freq >= sample_rate * 0.46 {
            return Self::IDENTITY;
        }
        let a = 10_f32.powf(gain_db / 40.);
        let w0 = TAU * freq / sample_rate;
        let (sin_w0, cos_w0) = w0.sin_cos();

        let (b0, b1, b2, a0, a1, a2) = if ix == 0 {
            // Low shelf (S = 1.0 -> Q = 1/sqrt(2))
            let alpha = sin_w0 / std::f32::consts::SQRT_2;
            let two_sqrt_a_alpha = 2. * a.sqrt() * alpha;
            (
                a * ((a + 1.) - (a - 1.) * cos_w0 + two_sqrt_a_alpha),
                2. * a * ((a - 1.) - (a + 1.) * cos_w0),
                a * ((a + 1.) - (a - 1.) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.) + (a - 1.) * cos_w0 + two_sqrt_a_alpha,
                -2. * ((a - 1.) + (a + 1.) * cos_w0),
                (a + 1.) + (a - 1.) * cos_w0 - two_sqrt_a_alpha,
            )
        } else if ix == EQ_BANDS - 1 {
            // High shelf
            let alpha = sin_w0 / std::f32::consts::SQRT_2;
            let two_sqrt_a_alpha = 2. * a.sqrt() * alpha;
            (
                a * ((a + 1.) + (a - 1.) * cos_w0 + two_sqrt_a_alpha),
                -2. * a * ((a - 1.) + (a + 1.) * cos_w0),
                a * ((a + 1.) + (a - 1.) * cos_w0 - two_sqrt_a_alpha),
                (a + 1.) - (a - 1.) * cos_w0 + two_sqrt_a_alpha,
                2. * ((a - 1.) - (a + 1.) * cos_w0),
                (a + 1.) - (a - 1.) * cos_w0 - two_sqrt_a_alpha,
            )
        } else {
            // Peaking EQ (~1 octave bandwidth: Q = 1.41)
            let alpha = sin_w0 / (2. * 1.41);
            (
                1. + alpha * a,
                -2. * cos_w0,
                1. - alpha * a,
                1. + alpha / a,
                -2. * cos_w0,
                1. - alpha / a,
            )
        };

        let inv_a0 = 1. / a0;
        Self {
            b0: b0 * inv_a0,
            b1: b1 * inv_a0,
            b2: b2 * inv_a0,
            a1: a1 * inv_a0,
            a2: a2 * inv_a0,
            active: true,
        }
    }

    #[inline]
    fn process(self, x: f32, z: &mut [f32; 2]) -> f32 {
        let y = self.b0 * x + z[0];
        z[0] = self.b1 * x - self.a1 * y + z[1];
        z[1] = self.b2 * x - self.a2 * y;
        y
    }
}

/// Wraps a `rodio::Source` and applies live 10-band equalization.
pub struct Equalized<S> {
    inner: S,
    params: Arc<EqParams>,
    enabled: bool,
    last_version: u64,
    last_rate: u32,
    filters: [Biquad; EQ_BANDS],
    /// Direct Form II Transposed delay state: `[channel][band] = [z1, z2]`.
    state: Vec<[[f32; 2]; EQ_BANDS]>,
    channel_ix: usize,
    channels: usize,
}

impl<S: Source> Equalized<S> {
    pub fn new(inner: S, params: Arc<EqParams>) -> Self {
        let channels = inner.channels().get() as usize;
        let mut eq = Self {
            inner,
            params,
            enabled: false,
            last_version: 0,
            last_rate: 0,
            filters: [Biquad::IDENTITY; EQ_BANDS],
            state: vec![[[0.; 2]; EQ_BANDS]; channels.max(1)],
            channel_ix: 0,
            channels: channels.max(1),
        };
        eq.sync_filters();
        eq
    }

    fn sync_filters(&mut self) {
        let rate = self.inner.sample_rate().get();
        let ver = self.params.version.load(Relaxed);
        if ver == self.last_version && rate == self.last_rate {
            return;
        }
        let (enabled, bands, ver) = self.params.snapshot();
        self.enabled = enabled;
        self.last_version = ver;
        self.last_rate = rate;
        for (ix, db) in bands.into_iter().enumerate() {
            self.filters[ix] = Biquad::from_band(ix, db, rate as f32);
        }
    }

    fn clear_state(&mut self) {
        self.state.fill([[0.; 2]; EQ_BANDS]);
        self.channel_ix = 0;
    }
}

impl<S: Source> Iterator for Equalized<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        let sample = self.inner.next()?;
        if self.channel_ix == 0 {
            let ch = self.inner.channels().get() as usize;
            if ch != self.channels && ch > 0 {
                self.channels = ch;
                self.state.resize(ch, [[0.; 2]; EQ_BANDS]);
            }
            self.sync_filters();
        }
        let ch = self.channel_ix;
        self.channel_ix = (ch + 1) % self.channels;

        if !self.enabled {
            return Some(sample);
        }

        let mut x = sample;
        let ch_state = &mut self.state[ch];
        for (filter, z) in self.filters.iter().zip(ch_state.iter_mut()) {
            if filter.active {
                x = filter.process(x, z);
            }
        }
        // Soft-limit peaks above 0.98 so heavy +12 dB boosts never hard-clip.
        if x.abs() > 0.98 {
            x = x.signum() * (0.98 + 0.02 * ((x.abs() - 0.98) / 0.02).tanh());
        }
        Some(x)
    }
}

impl<S: Source> Source for Equalized<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.inner.current_span_len()
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        let res = self.inner.try_seek(pos);
        if res.is_ok() {
            self.clear_state();
        }
        res
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;

    const RATE: u32 = 44_100;

    fn sine(freq: f32, frames: usize) -> SamplesBuffer {
        let mut data = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let s = 0.25 * (TAU * freq * n as f32 / RATE as f32).sin();
            data.push(s);
            data.push(s);
        }
        SamplesBuffer::new(
            ChannelCount::new(2).unwrap(),
            SampleRate::new(RATE).unwrap(),
            data,
        )
    }

    fn rms_tail(samples: &[f32]) -> f32 {
        let tail = &samples[samples.len() / 2..];
        let sum: f32 = tail.iter().map(|s| s * s).sum();
        (sum / tail.len() as f32).sqrt()
    }

    #[test]
    fn bypass_is_bit_exact() {
        let src = sine(440., 2000);
        let expected: Vec<f32> = sine(440., 2000).collect();
        let params = EqParams::new(false, EqPreset::BassBoost.bands());
        let actual: Vec<f32> = Equalized::new(src, params).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn flat_bands_preserve_signal() {
        let expected: Vec<f32> = sine(1000., 2000).collect();
        let params = EqParams::new(true, EqPreset::Flat.bands());
        let actual: Vec<f32> = Equalized::new(sine(1000., 2000), params).collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn bass_boost_amplifies_low_frequencies_and_leaves_highs_alone() {
        let mut bands = [0.; EQ_BANDS];
        bands[1] = 6.0; // +6 dB at 64 Hz (~2× amplitude)
        let params = EqParams::new(true, bands);

        let low_in: Vec<f32> = sine(64., 8000).collect();
        let low_out: Vec<f32> = Equalized::new(sine(64., 8000), params.clone()).collect();
        let low_ratio = rms_tail(&low_out) / rms_tail(&low_in);
        assert!(
            (1.8..2.2).contains(&low_ratio),
            "expected ~2× gain at 64 Hz, got {low_ratio}"
        );

        let high_in: Vec<f32> = sine(8000., 8000).collect();
        let high_out: Vec<f32> = Equalized::new(sine(8000., 8000), params).collect();
        let high_ratio = rms_tail(&high_out) / rms_tail(&high_in);
        assert!(
            (0.95..1.05).contains(&high_ratio),
            "expected ~1× gain at 8 kHz, got {high_ratio}"
        );
    }

    #[test]
    fn live_update_changes_response_without_recreating_source() {
        let params = EqParams::new(true, [0.; EQ_BANDS]);
        let mut eq = Equalized::new(sine(1000., 10_000), params.clone());
        let first_half: Vec<f32> = eq.by_ref().take(10_000).collect();

        let mut cut = [0.; EQ_BANDS];
        cut[5] = -12.0; // -12 dB at 1 kHz (~0.25× amplitude)
        params.update(true, cut);
        let second_half: Vec<f32> = eq.collect();

        let ratio = rms_tail(&second_half) / rms_tail(&first_half);
        assert!(ratio < 0.35, "expected strong 1 kHz cut, got {ratio}");
    }
}
