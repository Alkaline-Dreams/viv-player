//! Playback: play, pause, seek, volume, and what happens when a song ends.

use std::{path::PathBuf, time::Duration};

use gpui::{Context, Window};

use crate::{
    APP_NAME,
    app::{
        MusicPlayer,
        lyrics::shift,
        state::{NavView, SliderKind, Track},
    },
    audio::{
        engine::AudioEngine,
        media_keys::{MediaKey, NowPlaying, PlayState},
        playback::{self, Repeat, ShufflePick},
    },
    lyrics::backdrop::LyricsBackdrop,
    settings::palette,
    tags::metadata,
};

const HISTORY_LIMIT: usize = 500;

impl MusicPlayer {
    /// Act on media keys pressed since the last tick, then tell the system
    /// what's playing. Runs from the timer rather than rendering so it keeps
    /// working while the window is minimized.
    fn sync_media_keys(&mut self, cx: &mut Context<Self>) {
        let Some(keys) = &self.media_keys else { return };
        for key in keys.take_pressed() {
            match key {
                MediaKey::Play if !self.is_playing() => self.toggle_play(cx),
                MediaKey::Pause if self.is_playing() => self.toggle_play(cx),
                MediaKey::Play | MediaKey::Pause => {}
                MediaKey::Next => self.next(cx),
                MediaKey::Previous => self.prev(cx),
                MediaKey::Stop => self.stop(cx),
            }
        }
        let state = if self.is_playing() {
            PlayState::Playing
        } else if self.active {
            PlayState::Paused
        } else {
            PlayState::Stopped
        };
        let song = self
            .current
            .and_then(|ix| self.tracks.get(ix))
            .map(|t| NowPlaying {
                title: t.title.clone(),
                artist: t.artist.clone().unwrap_or_default(),
                album: t.album.clone().unwrap_or_default(),
                cover: t.thumb.clone(),
            });
        if let Some(keys) = &mut self.media_keys {
            keys.update(state, song);
        }
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        self.sync_media_keys(cx);
        let mut notify = false;
        self.save_countdown = self.save_countdown.saturating_sub(1);
        if self.save_countdown == 0 {
            self.save_countdown = 10;
            notify |= self.save_periodic(cx);
        }

        let Some(engine) = &self.engine else {
            if notify {
                cx.notify();
            }
            return;
        };
        if !self.active || self.swapping_file {
            if notify {
                cx.notify();
            }
            return;
        }
        if engine.is_empty() {
            self.active = false;
            self.track_ended(cx);
        } else {
            self.position = engine.position();
            if let Some(fade) = self.crossfade_due() {
                self.advance(fade, cx);
            } else {
                self.update_lyric_line();
            }
        }
        cx.notify();
    }

    pub(crate) fn sync_window_title(&mut self, window: &mut Window) {
        let track = self.current.and_then(|ix| self.tracks.get(ix));
        let title = match track {
            Some(t) if self.active => match &t.artist {
                Some(artist) => format!("{} - {artist}", t.title),
                None => t.title.to_string(),
            },
            _ => APP_NAME.to_string(),
        };
        if title != self.window_title {
            window.set_window_title(&title);
            self.window_title = title;
        }
    }

    fn ensure_engine(&mut self) -> bool {
        if self.engine.is_some() {
            return true;
        }
        match AudioEngine::new() {
            Ok(engine) => {
                engine.set_volume(self.settings.volume);
                self.engine = Some(engine);
                self.status = None;
                true
            }
            Err(err) => {
                self.status = Some(format!("{err:#}").into());
                false
            }
        }
    }

    pub(crate) fn play_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.play_index_with(ix, true, true, Duration::ZERO, cx);
    }

    fn play_index_with(
        &mut self,
        ix: usize,
        record: bool,
        clear_forward: bool,
        crossfade: Duration,
        cx: &mut Context<Self>,
    ) {
        if !self.ensure_engine() {
            cx.notify();
            return;
        }
        if ix >= self.tracks.len() {
            return;
        }

        // Consume a one-off "Play next" / "Add to queue" track once we move on,
        // so it doesn't linger and replay on every Repeat All loop.
        let mut ix = ix;
        if let Some(old) = self.current
            && old != ix
            && self.tracks.len() > 1
            && self.tracks.get(old).is_some_and(|t| t.transient)
        {
            let removed_id = self.tracks[old].id;
            self.history.retain(|&id| id != removed_id);
            self.forward.retain(|&id| id != removed_id);
            self.up_next_queue.retain(|&id| id != removed_id);
            self.tracks.remove(old);
            if old < ix {
                ix -= 1;
            }
            self.current = None;
        }

        let track = &self.tracks[ix];
        let track_id = track.id;
        let path = track.path.clone();
        let tag_duration = track.duration;
        let same_track = self.current == Some(ix) && self.meta.is_some();

        if clear_forward {
            self.forward.clear();
        }
        if self.current != Some(ix) {
            self.meta = None;
            if record
                && self.shuffle
                && let Some(leaving) = self.current.and_then(|c| self.tracks.get(c))
            {
                self.history.push(leaving.id);
                if self.history.len() > HISTORY_LIMIT {
                    self.history.remove(0);
                }
            }
        }
        let resume_pos = if self.current == Some(ix) {
            self.restored_resume_pos.take()
        } else {
            self.restored_resume_pos = None;
            None
        };
        self.tracks[ix].played = true;
        self.up_next_queue.retain(|&id| id != track_id);
        self.current = Some(ix);
        self.position = Duration::ZERO;
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();

        let gain = self.gain_for(&path);
        let loaded = self.engine.as_ref().unwrap().load(&path, gain, crossfade);
        match loaded {
            Ok(duration) => {
                self.duration = duration.or(tag_duration);
                self.active = true;
                self.status = None;
                if let Some(pos) = resume_pos
                    && self.duration.is_none_or(|d| {
                        d > Duration::from_secs(2) && pos + Duration::from_secs(1) < d
                    })
                    && let Some(engine) = &self.engine
                    && engine.seek(pos).is_ok()
                {
                    self.position = pos;
                }
                self.measure_loudness(cx);
                if same_track {
                    self.update_lyric_line();
                } else {
                    self.load_metadata(track_id, path, cx);
                }
            }
            Err(err) => {
                // Don't leave the previous song playing on its own.
                if let Some(engine) = &self.engine {
                    engine.stop();
                }
                self.duration = None;
                self.active = false;
                self.meta = None;
                self.lyrics_bg
                    .set_backdrop(LyricsBackdrop::from_accent(palette().accent));
                self.status = Some(format!("{err:#}").into());
            }
        }
        cx.notify();
    }

    pub(crate) fn load_metadata(&mut self, track_id: u64, path: PathBuf, cx: &mut Context<Self>) {
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::read(&path) }
        });
        cx.spawn(async move |this, cx| {
            let meta = task.await;
            this.update(cx, |this, cx| {
                let still_current = this
                    .current
                    .and_then(|c| this.tracks.get(c))
                    .is_some_and(|t| t.id == track_id);
                if still_current {
                    let next_bd = meta
                        .backdrop
                        .clone()
                        .unwrap_or_else(|| LyricsBackdrop::from_accent(palette().accent));
                    this.lyrics_bg.set_backdrop(next_bd);
                    this.meta = Some(meta);
                    this.lyrics_anim.reset();
                    this.lyrics_smooth.sync();
                    this.update_lyric_line();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_play(&mut self, cx: &mut Context<Self>) {
        if self.active {
            if let Some(engine) = &self.engine {
                if engine.is_paused() {
                    engine.play();
                } else {
                    engine.pause();
                }
                cx.notify();
            }
        } else if !self.tracks.is_empty() {
            self.play_index(self.current.unwrap_or(0), cx);
        } else if !self.library_tracks.is_empty() {
            // Pressing Play on an empty queue plays from whichever view is open.
            self.ensure_view_cache();
            match self.nav.clone() {
                NavView::Playlist(pl_ix) => {
                    if let Some(paths) = self
                        .library_store
                        .playlists
                        .get(pl_ix)
                        .map(|p| p.tracks.clone())
                        .filter(|p| !p.is_empty())
                    {
                        self.play_playlist(pl_ix, &paths, 0, self.shuffle, cx);
                    }
                }
                NavView::AlbumDetail(key) => {
                    if let Some(indices) = self
                        .view_cache
                        .all_albums
                        .iter()
                        .find(|a| a.key == key)
                        .map(|a| a.track_indices.clone())
                        .filter(|v| !v.is_empty())
                    {
                        if self.shuffle {
                            self.shuffle_library_list(&indices, cx);
                        } else {
                            self.play_library_list(&indices, 0, cx);
                        }
                    }
                }
                NavView::ArtistDetail(key) => {
                    if let Some(indices) = self
                        .view_cache
                        .all_artists
                        .iter()
                        .find(|a| a.key == key)
                        .map(|a| a.track_indices.clone())
                        .filter(|v| !v.is_empty())
                    {
                        if self.shuffle {
                            self.shuffle_library_list(&indices, cx);
                        } else {
                            self.play_library_list(&indices, 0, cx);
                        }
                    }
                }
                _ => self.play_visible_library(self.shuffle, cx),
            }
        }
    }

    pub(crate) fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.stop();
        }
        self.active = false;
        self.position = Duration::ZERO;
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        cx.notify();
    }

    fn track_ended(&mut self, cx: &mut Context<Self>) {
        match self.current {
            Some(ix) if self.repeat == Repeat::One => self.play_index(ix, cx),
            _ => self.next(cx),
        }
    }

    /// How long to crossfade for, when it's time to move on to the next song.
    fn crossfade_due(&self) -> Option<Duration> {
        if self.settings.crossfade_secs == 0
            || self.repeat == Repeat::One
            || self.dragging == Some(SliderKind::Seek)
            || !self.is_playing()
        {
            return None;
        }
        let wanted = Duration::from_secs(self.settings.crossfade_secs.into());
        playback::crossfade_due(wanted, self.duration?, self.position).filter(|_| self.has_next())
    }

    /// Whether [`Self::next`] would play something rather than stop.
    fn has_next(&self) -> bool {
        if self.repeat != Repeat::Off || !self.up_next_queue.is_empty() {
            return true;
        }
        if self.shuffle {
            let unplayed = |(ix, t): (usize, &Track)| !t.played && Some(ix) != self.current;
            !self.forward.is_empty() || self.tracks.iter().enumerate().any(unplayed)
        } else {
            playback::next_in_order(self.current, self.tracks.len(), false).is_some()
        }
    }

    pub(crate) fn next(&mut self, cx: &mut Context<Self>) {
        self.advance(Duration::ZERO, cx);
    }

    /// Move on to the next song, crossfading into it unless `crossfade` is zero.
    fn advance(&mut self, crossfade: Duration, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        let wrap = self.repeat != Repeat::Off;
        // Explicitly queued ("Play next" / "Add to queue") songs always play
        // first in order, regardless of whether Shuffle is enabled.
        while !self.up_next_queue.is_empty() {
            let id = self.up_next_queue.remove(0);
            if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                self.play_index_with(ix, true, false, crossfade, cx);
                return;
            }
        }
        if self.shuffle {
            while let Some(id) = self.forward.pop() {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    self.play_index_with(ix, true, false, crossfade, cx);
                    return;
                }
            }
        }
        let pick = if self.shuffle {
            let played: Vec<bool> = self.tracks.iter().map(|t| t.played).collect();
            match playback::shuffle_pick(&played, self.current, wrap, &mut self.rng) {
                ShufflePick::Play(ix) => Some(ix),
                ShufflePick::NewRound(ix) => {
                    self.tracks.iter_mut().for_each(|t| t.played = false);
                    Some(ix)
                }
                ShufflePick::Done => None,
            }
        } else {
            playback::next_in_order(self.current, self.tracks.len(), wrap)
        };
        match pick {
            Some(ix) => self.play_index_with(ix, true, true, crossfade, cx),
            None => {
                if let Some(old) = self.current
                    && self.tracks.len() > 1
                    && self.tracks.get(old).is_some_and(|t| t.transient)
                {
                    let removed_id = self.tracks[old].id;
                    self.history.retain(|&id| id != removed_id);
                    self.forward.retain(|&id| id != removed_id);
                    self.up_next_queue.retain(|&id| id != removed_id);
                    self.tracks.remove(old);
                    self.current = Some(old.saturating_sub(1).min(self.tracks.len() - 1));
                }
                self.stop(cx);
            }
        }
    }

    pub(crate) fn prev(&mut self, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        if self.active && self.position > Duration::from_secs(3) {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        if self.shuffle {
            while let Some(id) = self.history.pop() {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    if let Some(leaving) = self.current.and_then(|c| self.tracks.get(c)) {
                        self.forward.push(leaving.id);
                    }
                    self.play_index_with(ix, false, false, Duration::ZERO, cx);
                    return;
                }
            }
            if self.active {
                self.seek_to(Duration::ZERO, cx);
            } else {
                self.play_index(self.current.unwrap_or(0), cx);
            }
            return;
        }
        if self.active && self.current == Some(0) && self.repeat == Repeat::Off {
            self.seek_to(Duration::ZERO, cx);
            return;
        }
        let last = self.tracks.len() - 1;
        let ix = match self.current {
            Some(0) if self.repeat != Repeat::Off => last,
            Some(c) => c.saturating_sub(1).min(last),
            None => 0,
        };
        self.play_index(ix, cx);
    }

    pub(crate) fn seek_relative(&mut self, delta_secs: i32, cx: &mut Context<Self>) {
        if !self.can_seek() {
            return;
        }
        let base = self.live_position();
        let target = shift(base, delta_secs * 1000);
        let clamped = match self.duration {
            Some(d) if d > Duration::from_millis(100) => target.min(d - Duration::from_millis(50)),
            _ => target,
        };
        self.seek_to(clamped, cx);
    }

    pub(crate) fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        self.history.clear();
        self.forward.clear();
        for (i, track) in self.tracks.iter_mut().enumerate() {
            track.played = self.current == Some(i);
        }
        cx.notify();
    }

    pub(crate) fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat = self.repeat.cycle();
        cx.notify();
    }

    pub(crate) fn can_seek(&self) -> bool {
        self.active && self.duration.is_some_and(|d| !d.is_zero())
    }

    pub(crate) fn seek_fraction(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if let Some(duration) = self.duration {
            let fraction = fraction.clamp(0.0, 1.0);
            let pos = if fraction >= 1.0 && duration > Duration::from_millis(100) {
                duration - Duration::from_millis(50)
            } else {
                duration.mul_f32(fraction)
            };
            self.seek_to(pos, cx);
        }
    }

    pub(crate) fn seek_to(&mut self, pos: Duration, cx: &mut Context<Self>) {
        let Some(engine) = &self.engine else { return };
        if !self.active {
            return;
        }
        match engine.seek(pos) {
            Ok(()) => {
                self.position = pos;
                self.status = None;
                self.update_lyric_line();
            }
            Err(err) => self.status = Some(format!("{err:#}").into()),
        }
        cx.notify();
    }

    pub(crate) fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        if let Some(engine) = &self.engine {
            engine.set_volume(volume);
            cx.notify();
        }
    }

    pub(crate) fn volume(&self) -> f32 {
        self.engine
            .as_ref()
            .map(super::super::audio::engine::AudioEngine::volume)
            .unwrap_or(0.0)
    }

    pub(crate) fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let volume = self.volume();
        if volume > 0.0 {
            self.volume_before_mute = volume;
            self.set_volume(0.0, cx);
        } else {
            self.set_volume(self.volume_before_mute.max(0.05), cx);
        }
    }

    pub(crate) fn is_playing(&self) -> bool {
        self.active && self.engine.as_ref().is_some_and(|e| !e.is_paused())
    }
}
