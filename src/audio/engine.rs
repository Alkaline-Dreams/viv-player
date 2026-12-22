//! Thin wrapper around rodio that owns the output device, the playing song,
//! the one waiting to follow it without a gap and, during a crossfade, the one
//! fading out.

use std::{
    cell::{Cell, RefCell},
    fs::File,
    io::{BufReader, Cursor},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::{Context as _, Result};
use rodio::{
    Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source,
    cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
    },
};

use crate::audio::{
    gapless::{Ticket, Waiting},
    levels::{Leveled, Levels},
};

/// One song on its way to the speakers.
struct Voice {
    player: Player,
    levels: Arc<Levels>,
}

type SongFile = Decoder<BufReader<File>>;

/// The next song, waiting in the same player as the playing one.
struct NextSong {
    track_id: u64,
    path: PathBuf,
    duration: Option<Duration>,
    levels: Arc<Levels>,
    ticket: Ticket<Leveled<SongFile>>,
}

/// The waiting song, now that it has started.
pub struct GaplessTransition {
    pub track_id: u64,
    pub path: PathBuf,
    pub duration: Option<Duration>,
}

/// An opened song for [`AudioEngine::queue_gapless`].
pub struct PreparedTrack {
    pub track_id: u64,
    pub path: PathBuf,
    decoder: SongFile,
}

/// Blocking: open a song ahead of time.
pub fn prepare_track(track_id: u64, path: PathBuf) -> Result<PreparedTrack> {
    let decoder = open_song(&path)?;
    Ok(PreparedTrack {
        track_id,
        path,
        decoder,
    })
}

fn open_song(path: &Path) -> Result<SongFile> {
    let file = File::open(path).with_context(|| format!("could not open {}", path.display()))?;
    Decoder::try_from(file)
        .with_context(|| format!("unsupported or corrupt file: {}", path.display()))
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
            if dev.description().is_ok_and(|desc| desc.name() == wanted)
                && let Ok(sink) =
                    DeviceSinkBuilder::from_device(dev).and_then(|b| b.open_sink_or_fallback())
            {
                return Ok(sink);
            }
        }
    }
    DeviceSinkBuilder::open_default_sink().context("could not open audio output device")
}

pub struct AudioEngine {
    // The device sink must stay alive for as long as we want sound.
    _sink: MixerDeviceSink,
    playing: RefCell<Voice>,
    /// The previous song while it fades out under the playing one.
    leaving: RefCell<Option<Voice>>,
    /// The song waiting to follow the playing one.
    waiting: RefCell<Option<NextSong>>,
    /// User-facing slider volume in `[0.0, 1.0]`, mapped through a perceptual
    /// quadratic curve so 10%–70% feels natural to human hearing.
    ui_volume: Cell<f32>,
    muted: Cell<bool>,
}

impl AudioEngine {
    /// Use the output device called `device_name`, or the default one if it's
    /// `None` or not there.
    pub fn new(device_name: Option<&str>) -> Result<Self> {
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
            waiting: RefCell::new(None),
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
        let decoder = open_song(path)?;
        let duration = decoder.total_duration();

        self.drop_waiting();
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

    /// Have a song follow the playing one without a gap.
    pub fn queue_gapless(&self, next: PreparedTrack, gain: f32) {
        self.drop_waiting();
        let levels = Levels::new(gain);
        let duration = next.decoder.total_duration();
        let song = Leveled::new(next.decoder, levels.clone(), Duration::ZERO);
        let (song, ticket) = Waiting::new(song);
        self.playing.borrow().player.append(song);
        self.waiting.replace(Some(NextSong {
            track_id: next.track_id,
            path: next.path,
            duration,
            levels,
            ticket,
        }));
    }

    /// Take the waiting song back, unless it just started: then
    /// [`Self::take_gapless_started`] still has to report it.
    pub fn cancel_gapless(&self) {
        let mut waiting = self.waiting.borrow_mut();
        if let Some(next) = waiting.take()
            && let Err(ticket) = next.ticket.cancel()
        {
            *waiting = Some(NextSong { ticket, ..next });
        }
    }

    /// Forget the waiting song whether it started or not, because the player
    /// it's in is being replaced or stopped.
    fn drop_waiting(&self) {
        if let Some(next) = self.waiting.take() {
            let _ = next.ticket.cancel();
        }
    }

    /// The `track_id` of the waiting song.
    pub fn gapless_track_id(&self) -> Option<u64> {
        self.waiting.borrow().as_ref().map(|next| next.track_id)
    }

    /// Reports the waiting song once, after it started.
    pub fn take_gapless_started(&self) -> Option<GaplessTransition> {
        let next = self
            .waiting
            .borrow_mut()
            .take_if(|next| next.ticket.has_started())?;
        self.playing.borrow_mut().levels = next.levels;
        Some(GaplessTransition {
            track_id: next.track_id,
            path: next.path,
            duration: next.duration,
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
        self.drop_waiting();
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

    /// The playing song's controls, and what it sounds like right now.
    pub fn levels(&self) -> Arc<Levels> {
        self.playing.borrow().levels.clone()
    }

    /// Play a short sound over whatever is playing, paused or not, at the
    /// volume the slider sets.
    pub fn play_effect(&self, sound: &'static [u8]) -> Result<()> {
        let decoder = Decoder::try_from(Cursor::new(sound)).context("unsupported sound")?;
        self._sink
            .mixer()
            .add(decoder.amplify(self.output_volume()));
        Ok(())
    }

    /// Glide the playing song to a new loudness correction.
    pub fn set_gain(&self, gain: f32) {
        self.playing.borrow().levels.set_gain(gain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_apple_lossless() {
        // A quarter of a second of a 440 Hz tone, from ffmpeg.
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/audio/testdata/alac.m4a");
        let song = open_song(Path::new(path)).unwrap();
        assert_eq!(
            (song.sample_rate().get(), song.channels().get()),
            (44_100, 1)
        );
        let samples: Vec<f32> = song.collect();
        assert_eq!(samples.len(), 11_025);
        let crossings = samples
            .windows(2)
            .filter(|pair| pair[0] < 0. && pair[1] >= 0.)
            .count();
        assert!((108..=111).contains(&crossings), "{crossings}");
    }
}
