//! Background waveform peak & RMS extraction for visual seek bars and the Lyrics Editor.
//!
//! Decodes an audio file off the UI thread and downsamples its amplitude
//! envelope into [`WAVEFORM_BUCKETS`] normalized `[0.0, 1.0]` peak and RMS
//! values. Storing both lets loud mastered tracks still show vocal phrases and
//! drum transients clearly instead of a flat brick.

use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{BufReader, Cursor},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

use rodio::{Decoder, Source};

/// Number of buckets stored per track. High enough that even at 8× zoom in the
/// Lyrics Editor every bar maps to ~20–30 ms of audio.
pub const WAVEFORM_BUCKETS: usize = 1600;

/// Files up to this size are read into memory in one go so they aren't held
/// open on disk while decoding.
const READ_WHOLE_LIMIT: u64 = 24 * 1024 * 1024;

/// How many recent tracks' waveforms stay cached in RAM (~12.8 KB each).
const MAX_CACHED: usize = 12;

#[derive(Clone, Debug)]
pub struct Waveform {
    /// Normalized peak amplitude in `[0.0, 1.0]` per bucket.
    pub peaks: Arc<[f32]>,
    /// Normalized RMS energy in `[0.0, 1.0]` per bucket (shows internal
    /// dynamics even on heavily compressed / brickwall-mastered tracks).
    pub rms: Arc<[f32]>,
}

impl Waveform {
    /// Peak amplitude across the normalized time range `[start_frac, end_frac]`.
    pub fn sample_range(&self, start_frac: f32, end_frac: f32) -> f32 {
        self.sample_pair(start_frac, end_frac).0
    }

    /// `(peak, rms)` across the normalized time range `[start_frac, end_frac]`.
    pub fn sample_pair(&self, start_frac: f32, end_frac: f32) -> (f32, f32) {
        let n = self.peaks.len();
        if n == 0 {
            return (0., 0.);
        }
        let lo = ((start_frac.clamp(0., 1.) * n as f32).floor() as usize).min(n - 1);
        let hi = ((end_frac.clamp(0., 1.) * n as f32).ceil() as usize)
            .max(lo + 1)
            .min(n);
        let mut peak = 0_f32;
        let mut rms_sum = 0_f32;
        for i in lo..hi {
            if self.peaks[i] > peak {
                peak = self.peaks[i];
            }
            rms_sum += self.rms[i];
        }
        (peak, rms_sum / (hi - lo) as f32)
    }
}

type CacheKey = (PathBuf, u64, u64);

#[derive(Default)]
struct WaveformCache {
    map: HashMap<CacheKey, Waveform>,
    order: VecDeque<CacheKey>,
}

impl WaveformCache {
    fn get(&self, key: &CacheKey) -> Option<Waveform> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: CacheKey, value: Waveform) {
        if let Some(slot) = self.map.get_mut(&key) {
            *slot = value;
            return;
        }
        while self.map.len() >= MAX_CACHED {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }
}

static CACHE: LazyLock<Mutex<WaveformCache>> = LazyLock::new(Default::default);

/// Blocking: extract normalized waveform peaks & RMS for `path` (call off UI thread).
pub fn extract(path: &Path) -> Option<Waveform> {
    let stamp = crate::library::file_stamp(path).unwrap_or((0, 0));
    let key = (path.to_path_buf(), stamp.0, stamp.1);
    if let Some(hit) = CACHE.lock().unwrap().get(&key) {
        return Some(hit);
    }

    let (peaks, rms) = if stamp.1 > 0 && stamp.1 <= READ_WHOLE_LIMIT {
        let bytes = std::fs::read(path).ok()?;
        let decoder = Decoder::new(Cursor::new(bytes)).ok()?;
        envelope_from_source(decoder, WAVEFORM_BUCKETS)
    } else {
        let file = File::open(path).ok()?;
        let decoder = Decoder::new(BufReader::new(file)).ok()?;
        envelope_from_source(decoder, WAVEFORM_BUCKETS)
    };
    if peaks.is_empty() {
        return None;
    }
    let wf = Waveform {
        peaks: Arc::from(peaks),
        rms: Arc::from(rms),
    };
    CACHE.lock().unwrap().insert(key, wf.clone());
    Some(wf)
}

/// Compute `buckets` normalized `(peaks, rms)` vectors from any `rodio::Source`.
pub fn envelope_from_source<S: Source>(mut source: S, buckets: usize) -> (Vec<f32>, Vec<f32>) {
    if buckets == 0 {
        return (Vec::new(), Vec::new());
    }
    let channels = (source.channels().get() as usize).max(1);
    let rate = (source.sample_rate().get() as usize).max(1);
    let samples_per_block = ((rate / 100).max(64)) * channels;

    let mut raw_peak: Vec<f32> = Vec::with_capacity(4096);
    let mut raw_rms: Vec<f32> = Vec::with_capacity(4096);
    loop {
        let mut block_peak = 0_f32;
        let mut sum_sq = 0_f32;
        let mut count = 0usize;
        while count < samples_per_block {
            let Some(s) = source.next() else {
                break;
            };
            let a = s.abs();
            if a > block_peak {
                block_peak = a;
            }
            sum_sq += s * s;
            count += 1;
        }
        if count > 0 {
            raw_peak.push(block_peak);
            raw_rms.push((sum_sq / count as f32).sqrt());
        }
        if count < samples_per_block {
            break;
        }
    }
    if raw_peak.is_empty() {
        return (Vec::new(), Vec::new());
    }

    let mut out_peak = vec![0_f32; buckets];
    let mut out_rms = vec![0_f32; buckets];
    let n = raw_peak.len();
    for i in 0..buckets {
        let lo = (i * n) / buckets;
        let hi = (((i + 1) * n) / buckets).max(lo + 1).min(n);
        let mut p = 0_f32;
        let mut r = 0_f32;
        for j in lo..hi {
            if raw_peak[j] > p {
                p = raw_peak[j];
            }
            r += raw_rms[j];
        }
        out_peak[i] = p;
        out_rms[i] = r / (hi - lo) as f32;
    }

    let max_peak = out_peak.iter().copied().fold(0_f32, f32::max);
    if max_peak > 1e-5 {
        let inv = 1. / max_peak;
        for v in &mut out_peak {
            *v = (*v * inv).clamp(0., 1.);
        }
    }
    let max_rms = out_rms.iter().copied().fold(0_f32, f32::max);
    if max_rms > 1e-5 {
        let inv = 1. / max_rms;
        for v in &mut out_rms {
            // Mild contrast curve so vocal phrases and drum hits stand out.
            *v = (*v * inv).clamp(0., 1.).powf(1.25);
        }
    }
    (out_peak, out_rms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::{ChannelCount, SampleRate, buffer::SamplesBuffer};

    #[test]
    fn extracts_normalized_peaks_for_quiet_and_loud_sections() {
        let rate = 10_000_u32;
        let mut data = Vec::with_capacity(rate as usize * 4);
        for _ in 0..rate {
            data.push(0.2);
            data.push(-0.2);
        }
        for _ in 0..rate {
            data.push(0.8);
            data.push(-0.8);
        }
        let src = SamplesBuffer::new(
            ChannelCount::new(2).unwrap(),
            SampleRate::new(rate).unwrap(),
            data,
        );
        let (peaks, rms) = envelope_from_source(src, 100);
        assert_eq!(peaks.len(), 100);
        let wf = Waveform {
            peaks: Arc::from(peaks),
            rms: Arc::from(rms),
        };
        let quiet = wf.sample_range(0.1, 0.4);
        let loud = wf.sample_range(0.6, 0.9);
        assert!(
            loud > 0.95,
            "loud section should normalize near 1.0, got {loud}"
        );
        assert!(
            quiet > 0.20 && quiet < 0.35,
            "quiet section should be ~0.25, got {quiet}"
        );
    }
}
