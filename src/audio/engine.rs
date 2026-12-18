//! Thin wrapper around rodio that owns the output device, the playing song
//! and, during a crossfade, the one fading out.

use std::{
    cell::{Cell, RefCell},
    fs::File,
    path::Path,
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

use crate::audio::levels::{Leveled, Levels};

/// One song on its way to the speakers.
struct Voice {
    player: Player,
    levels: Arc<Levels>,
}

pub struct AudioEngine {
    // The device sink must stay alive for as long as we want sound.
    _sink: MixerDeviceSink,
    playing: RefCell<Voice>,
    /// The previous song while it fades out under the playing one.
    leaving: RefCell<Option<Voice>>,
    /// User-facing slider volume in `[0.0, 1.0]`, mapped through a perceptual
    /// quadratic curve so 10%–70% feels natural to human hearing.
    ui_volume: Cell<f32>,
    muted: Cell<bool>,
}

impl AudioEngine {
    pub fn new() -> Result<Self> {
        let mut sink =
            DeviceSinkBuilder::open_default_sink().context("could not open audio output device")?;
        sink.log_on_drop(false);
        let playing = RefCell::new(Voice {
            player: Player::connect_new(sink.mixer()),
            levels: Levels::new(1.),
        });
        let engine = Self {
            _sink: sink,
            playing,
            leaving: RefCell::new(None),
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

        let voice = Voice {
            player: Player::connect_new(self._sink.mixer()),
            levels: Levels::new(gain),
        };
        voice.player.set_volume(self.output_volume());
        let song = Leveled::new(decoder, voice.levels.clone(), crossfade);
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

    /// Glide the playing song to a new loudness correction.
    pub fn set_gain(&self, gain: f32) {
        self.playing.borrow().levels.set_gain(gain);
    }
}
