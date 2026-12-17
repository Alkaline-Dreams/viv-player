//! Thin wrapper around rodio that owns the output device and a single player.

use std::{fs::File, path::Path, time::Duration};

use anyhow::{Context as _, Result};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

pub struct AudioEngine {
    // The device sink must stay alive for as long as we want sound.
    _sink: MixerDeviceSink,
    player: Player,
}

impl AudioEngine {
    pub fn new() -> Result<Self> {
        let mut sink =
            DeviceSinkBuilder::open_default_sink().context("could not open audio output device")?;
        sink.log_on_drop(false);
        let player = Player::connect_new(sink.mixer());
        player.set_volume(0.7);
        Ok(Self {
            _sink: sink,
            player,
        })
    }

    /// Replace whatever is playing with `path` and start playback.
    /// Returns the track length when the decoder can tell.
    pub fn load(&self, path: &Path) -> Result<Option<Duration>> {
        let file = File::open(path).with_context(|| format!("could not open {}", path.display()))?;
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
        self.player.volume() as f32
    }

    pub fn set_volume(&self, volume: f32) {
        self.player.set_volume(volume.clamp(0.0, 1.0) as _);
    }
}
