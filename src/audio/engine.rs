//! Thin wrapper around rodio that owns the output device, the playing song,
//! live 10-band EQ, sample-accurate gapless transitions, and crossfade voices.

use std::{
    cell::{Cell, RefCell},
    fs::File,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use rodio::{
    ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Sample, SampleRate, Source,
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
    },
    source::SeekError,
};

use crate::audio::{
    eq::{EQ_BANDS, EqParams, Equalized},
    levels::{Leveled, Levels},
};

/// One song on its way to the speakers.
struct Voice {
    player: Player,
    levels: Arc<Levels>,
}

/// A pre-decoded next track already appended to the active `Player` for a
/// 0.0 ms gapless transition.
struct GaplessSlot {
    track_id: u64,
    path: PathBuf,
    duration: Option<Duration>,
    levels: Arc<Levels>,
    started: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
}

/// Information returned once a gapless next track begins playing.
pub struct GaplessTransition {
    pub track_id: u64,
    pub path: PathBuf,
    pub duration: Option<Duration>,
}

/// Decoded audio ready to be appended gaplessly on the UI thread (opened and
/// probed on a background thread so playback never stutters).
pub struct PreparedTrack {
    pub track_id: u64,
    pub path: PathBuf,
    pub duration: Option<Duration>,
    decoder: Decoder<std::io::BufReader<File>>,
}

/// Open and probe an audio file off the UI thread for gapless pre-queueing.
pub fn prepare_track(track_id: u64, path: PathBuf) -> Result<PreparedTrack> {
    let file = File::open(&path).with_context(|| format!("could not open {}", path.display()))?;
    let decoder = Decoder::try_from(file)
        .with_context(|| format!("unsupported or corrupt file: {}", path.display()))?;
    let duration = decoder.total_duration();
    Ok(PreparedTrack {
        track_id,
        path,
        duration,
        decoder,
    })
}

/// List available audio output device names on the default host.
pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for dev in devices {
        if let Ok(desc) = dev.description() {
            let name = desc.name().to_string();
            if !name.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

fn open_sink(device_name: Option<&str>) -> Result<MixerDeviceSink> {
    if let Some(wanted) = device_name
        && let Ok(devices) = cpal::default_host().output_devices()
    {
        for dev in devices {
            if dev
                .description()
                .is_ok_and(|desc| desc.name() == wanted)
                && let Ok(sink) =
                    DeviceSinkBuilder::from_device(dev).and_then(|b| b.open_sink_or_fallback())
            {
                return Ok(sink);
            }
        }
    }
    DeviceSinkBuilder::open_default_sink().context("could not open audio output device")
}

/// Wraps a gaplessly-queued source so we know the exact sample it starts
/// playing and can drop it silently if the user changes the queue beforehand.
struct Notifying<S> {
    inner: S,
    started: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    fired: bool,
}

impl<S: Source> Iterator for Notifying<S> {
    type Item = Sample;

    fn next(&mut self) -> Option<Sample> {
        if !self.fired {
            if self.cancelled.load(Ordering::Acquire) {
                return None;
            }
            self.fired = true;
            self.started.store(true, Ordering::Release);
        }
        self.inner.next()
    }
}

impl<S: Source> Source for Notifying<S> {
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
        self.inner.try_seek(pos)
    }
}

pub struct AudioEngine {
    // The device sink must stay alive for as long as we want sound.
    _sink: MixerDeviceSink,
    playing: RefCell<Voice>,
    /// The previous song while it fades out under the playing one.
    leaving: RefCell<Option<Voice>>,
    /// Next song already appended to `playing.player` for gapless playback.
    gapless: RefCell<Option<GaplessSlot>>,
    /// Shared live 10-band EQ state for every active voice.
    eq: Arc<EqParams>,
    /// User-facing slider volume in `[0.0, 1.0]`, mapped through a perceptual
    /// quadratic curve so 10%–70% feels natural to human hearing.
    ui_volume: Cell<f32>,
    muted: Cell<bool>,
}

impl AudioEngine {
    pub fn new(
        device_name: Option<&str>,
        eq_enabled: bool,
        eq_bands: [f32; EQ_BANDS],
    ) -> Result<Self> {
        let mut sink = open_sink(device_name)?;
        sink.log_on_drop(false);
        let playing = RefCell::new(Voice {
            player: Player::connect_new(sink.mixer()),
            levels: Levels::new(1.),
        });
        let engine = Self {
            _sink: sink,
            playing,
            leaving: RefCell::new(None),
            gapless: RefCell::new(None),
            eq: EqParams::new(eq_enabled, eq_bands),
            ui_volume: Cell::new(0.7),
            muted: Cell::new(false),
        };
        engine.sync_volume();
        Ok(engine)
    }

    /// What the volume slider and mute come to.
    fn output_volume(&self) -> f32 {
        let v = self.ui_volume.get();
        if self.muted.get() { 0. } else { v * v }
    }

    fn sync_volume(&self) {
        let volume = self.output_volume();
        self.playing.borrow().player.set_volume(volume);
        if let Some(leaving) = &*self.leaving.borrow() {
            leaving.player.set_volume(volume);
        }
    }

    /// Start playing `path` at the loudness correction `gain`. The song that
    /// was playing fades out under it over `crossfade`, or stops right away
    /// when that is zero. Returns the track length when the decoder can tell.
    pub fn load(&self, path: &Path, gain: f32, crossfade: Duration) -> Result<Option<Duration>> {
        let file =
            File::open(path).with_context(|| format!("could not open {}", path.display()))?;
        let decoder = Decoder::try_from(file)
            .with_context(|| format!("unsupported or corrupt file: {}", path.display()))?;
        let duration = decoder.total_duration();

        self.cancel_gapless();
        let voice = Voice {
            player: Player::connect_new(self._sink.mixer()),
            levels: Levels::new(gain),
        };
        voice.player.set_volume(self.output_volume());
        let song = Equalized::new(
            Leveled::new(decoder, voice.levels.clone(), crossfade),
            self.eq.clone(),
        );
        voice.player.append(song);

        let previous = self.playing.replace(voice);
        let leaving = (!crossfade.is_zero()).then(|| {
            previous.levels.fade_out(crossfade);
            previous
        });
        // Dropping a voice stops it.
        self.leaving.replace(leaving);
        Ok(duration)
    }

    /// Append a pre-decoded next song directly to the active `Player` so it
    /// starts on the very next sample after the current track ends.
    pub fn queue_gapless(&self, prepared: PreparedTrack, gain: f32) {
        self.cancel_gapless();
        let levels = Levels::new(gain);
        let started = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let source = Notifying {
            inner: Equalized::new(
                Leveled::new(prepared.decoder, levels.clone(), Duration::ZERO),
                self.eq.clone(),
            ),
            started: started.clone(),
            cancelled: cancelled.clone(),
            fired: false,
        };
        self.playing.borrow().player.append(source);
        *self.gapless.borrow_mut() = Some(GaplessSlot {
            track_id: prepared.track_id,
            path: prepared.path,
            duration: prepared.duration,
            levels,
            started,
            cancelled,
        });
    }

    /// Silently discard any pre-queued gapless track without interrupting the
    /// currently playing song.
    pub fn cancel_gapless(&self) {
        if let Some(slot) = self.gapless.borrow_mut().take() {
            slot.cancelled.store(true, Ordering::Release);
        }
    }

    /// The `track_id` currently queued for gapless transition, if any.
    pub fn gapless_track_id(&self) -> Option<u64> {
        self.gapless.borrow().as_ref().map(|s| s.track_id)
    }

    /// If the pre-queued gapless track has started playing, promote its `Levels`
    /// to active and return its metadata so the app can advance its state.
    pub fn take_gapless_started(&self) -> Option<GaplessTransition> {
        let started = self
            .gapless
            .borrow()
            .as_ref()
            .is_some_and(|s| s.started.load(Ordering::Acquire));
        if !started {
            return None;
        }
        let slot = self.gapless.borrow_mut().take()?;
        self.playing.borrow_mut().levels = slot.levels;
        Some(GaplessTransition {
            track_id: slot.track_id,
            path: slot.path,
            duration: slot.duration,
        })
    }

    pub fn play(&self) {
        self.playing.borrow().player.play();
        if let Some(leaving) = &*self.leaving.borrow() {
            leaving.player.play();
        }
    }

    pub fn pause(&self) {
        self.playing.borrow().player.pause();
        if let Some(leaving) = &*self.leaving.borrow() {
            leaving.player.pause();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.playing.borrow().player.is_paused()
    }

    /// Stop playback and close the files.
    pub fn stop(&self) {
        self.cancel_gapless();
        self.end_crossfade();
        self.playing.borrow().player.clear();
    }

    /// Cut off a song that is still fading out, and close its file.
    pub fn end_crossfade(&self) {
        if let Some(leaving) = self.leaving.take() {
            leaving.player.clear();
        }
    }

    /// True once the current source has played to the end (or nothing is loaded).
    pub fn is_empty(&self) -> bool {
        self.playing.borrow().player.empty()
    }

    pub fn position(&self) -> Duration {
        self.playing.borrow().player.get_pos()
    }

    pub fn seek(&self, pos: Duration) -> Result<()> {
        self.cancel_gapless();
        self.end_crossfade();
        self.playing
            .borrow()
            .player
            .try_seek(pos)
            .map_err(|e| anyhow::anyhow!("seek failed: {e}"))
    }

    pub fn volume(&self) -> f32 {
        self.ui_volume.get()
    }

    pub fn set_volume(&self, volume: f32) {
        self.ui_volume.set(volume.clamp(0.0, 1.0));
        self.sync_volume();
    }

    /// Silence the output without touching the volume setting.
    pub fn mute(&self, muted: bool) {
        self.muted.set(muted);
        self.sync_volume();
    }

    pub fn is_muted(&self) -> bool {
        self.muted.get()
    }

    /// Glide the playing song to a new loudness correction.
    pub fn set_gain(&self, gain: f32) {
        self.playing.borrow().levels.set_gain(gain);
    }

    /// Update the live 10-band equalizer immediately on the audio thread.
    pub fn set_eq(&self, enabled: bool, bands: [f32; EQ_BANDS]) {
        self.eq.update(enabled, bands);
    }
}
