//! Thin wrapper around rodio that owns the output device and a single player.

use std::{cell::Cell, fs::File, path::Path, time::Duration};

use anyhow::{Context as _, Result};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

pub struct AudioEngine {
    // The device sink must stay alive for as long as we want sound.
    _sink: MixerDeviceSink,
    player: Player,
    /// User-facing slider volume in `[0.0, 1.0]`, mapped through a perceptual
    /// quadratic curve so 10%–70% feels natural to human hearing.
    ui_volume: Cell<f32>,
    /// Linear ReplayGain multiplier for the active track (`1.0` when disabled or untagged).
    track_gain: Cell<f32>,
    muted: Cell<bool>,
}

impl AudioEngine {
    pub fn new() -> Result<Self> {
        let mut sink =
            DeviceSinkBuilder::open_default_sink().context("could not open audio output device")?;
        sink.log_on_drop(false);
        let player = Player::connect_new(sink.mixer());
        let engine = Self {
            _sink: sink,
            player,
            ui_volume: Cell::new(0.7),
            track_gain: Cell::new(1.0),
            muted: Cell::new(false),
        };
        engine.sync_output_gain();
        Ok(engine)
    }

    fn sync_output_gain(&self) {
        let v = self.ui_volume.get().clamp(0.0, 1.0);
        let perceptual = v * v;
        let gain = if self.muted.get() {
            0.0
        } else {
            (perceptual * self.track_gain.get()).clamp(0.0, 2.0)
        };
        self.player.set_volume(gain as _);
    }

    /// Replace whatever is playing with `path` and start playback.
    /// Returns the track length when the decoder can tell.
    pub fn load(&self, path: &Path) -> Result<Option<Duration>> {
        let file =
            File::open(path).with_context(|| format!("could not open {}", path.display()))?;
        let decoder = Decoder::try_from(file)
            .with_context(|| format!("unsupported or corrupt file: {}", path.display()))?;
        let duration = decoder.total_duration();
        self.player.clear();
        self.player.append(decoder);
        self.player.play();
        Ok(duration)
    }

    pub fn play(&self) {
        self.player.play();
    }

    pub fn pause(&self) {
        self.player.pause();
    }

    pub fn is_paused(&self) -> bool {
        self.player.is_paused()
    }

    /// Stop playback and drop the queued source.
    pub fn stop(&self) {
        self.player.clear();
    }

    /// True once the current source has played to the end (or nothing is loaded).
    pub fn is_empty(&self) -> bool {
        self.player.empty()
    }

    pub fn position(&self) -> Duration {
        self.player.get_pos()
    }

    pub fn seek(&self, pos: Duration) -> Result<()> {
        self.player
            .try_seek(pos)
            .map_err(|e| anyhow::anyhow!("seek failed: {e}"))
    }

    pub fn volume(&self) -> f32 {
        self.ui_volume.get()
    }

    pub fn set_volume(&self, volume: f32) {
        self.ui_volume.set(volume.clamp(0.0, 1.0));
        self.sync_output_gain();
    }

    /// Silence the output without touching the volume setting.
    pub fn mute(&self, muted: bool) {
        self.muted.set(muted);
        self.sync_output_gain();
    }

    pub fn set_track_gain(&self, linear_gain: f32) {
        let g = if linear_gain.is_finite() && linear_gain > 0.0 {
            linear_gain.clamp(0.1, 2.5)
        } else {
            1.0
        };
        self.track_gain.set(g);
        self.sync_output_gain();
    }
}
