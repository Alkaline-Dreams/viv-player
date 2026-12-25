//! Playback: play, pause, seek, volume, and what happens when a song ends.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::{Context, Window};

use crate::{
    APP_NAME,
    app::{
        MusicPlayer,
        lyrics::shift,
        state::{NavView, SliderKind},
    },
    audio::{
        engine::{self, AudioEngine, GaplessTransition},
        media_keys::{MediaKey, NowPlaying, PlayState, Status},
        playback::{self, Repeat},
        waveform,
    },
    tags::metadata,
};

/// What the wolf says.
const BUDDY: &[u8] = include_bytes!("../../assets/sounds/buddy.mp3");
/// How many clicks in a row the wolf wants first.
const BUDDY_CLICKS: u8 = 5;
/// Longer than this between clicks starts the count again.
const BUDDY_GAP: Duration = Duration::from_millis(600);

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
                MediaKey::Seek(to) => self.seek_in_song(to, cx),
                MediaKey::Shuffle(on) if on != self.shuffle => self.toggle_shuffle(cx),
                MediaKey::Shuffle(_) => {}
                MediaKey::Repeat(repeat) => {
                    self.repeat = repeat;
                    cx.notify();
                }
            }
        }
        let state = if self.is_playing() {
            PlayState::Playing
        } else if self.active {
            PlayState::Paused
        } else {
            PlayState::Stopped
        };
        let song = self.current_track().map(|t| NowPlaying {
            title: t.title.clone(),
            artist: t.artist.clone().unwrap_or_default(),
            album: t.album.clone().unwrap_or_default(),
            cover: t.thumb.clone(),
        });
        let status = Status {
            state,
            song,
            shuffle: self.shuffle,
            repeat: self.repeat,
            position: self.position,
            length: self.duration.filter(|_| self.can_seek()),
        };
        if let Some(keys) = &mut self.media_keys {
            keys.update(status);
        }
    }

    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        self.decoded_images.dispatch_pending(cx);
        self.sync_media_keys(cx);
        self.hear(cx);
        // Tags being saved are known already, and a scan could read half of them.
        if self.scanning_library == 0 && !self.saving_tags() && self.folder_watcher.take_due() {
            self.rescan_library(cx);
        }
        self.save_countdown = self.save_countdown.saturating_sub(1);
        if self.save_countdown == 0 {
            self.save_countdown = 10;
            self.save_periodic(cx);
        }

        let Some(engine) = &self.engine else {
            return;
        };
        engine.tend();
        if !self.active || self.swapping_files > 0 {
            return;
        }
        if let Some(transition) = engine.take_gapless_started() {
            self.on_gapless_started(transition, cx);
        } else if engine.is_empty() {
            self.active = false;
            self.gapless_preparing = None;
            self.track_ended(cx);
            cx.notify();
        } else if !engine.is_paused() {
            self.position = engine.position();
            if let Some(fade) = self.crossfade_due() {
                self.advance(fade, cx);
            } else {
                self.maybe_prepare_gapless(cx);
                self.update_lyric_line();
            }
            // Redraw only when it shows: a second has passed, or the seek bar
            // has moved by a pixel. The sidebar's next cover may also be
            // waiting for a redraw to give up on.
            let shown = self.shown_progress();
            if shown != self.shown_progress || self.tints.cover_wait.is_some() {
                self.shown_progress = shown;
                cx.notify();
            }
        }
    }

    /// What the seek bar shows of how far the song is: the seconds played and
    /// left, and how many pixels of the bar are filled.
    fn shown_progress(&self) -> (u64, u64, u32) {
        let Some(duration) = self.duration.filter(|d| !d.is_zero()) else {
            return (self.position.as_secs(), 0, 0);
        };
        let seek_w = f32::from(self.seek_bounds.get().size.width);
        let width = if seek_w > 0. {
            seek_w
        } else if self.compact_layout() {
            self.window_width
        } else {
            0.
        };
        let filled = self.position.as_secs_f32() / duration.as_secs_f32() * width;
        (
            self.position.as_secs(),
            duration.saturating_sub(self.position).as_secs(),
            filled as u32,
        )
    }

    pub(crate) fn sync_window_title(&mut self, window: &mut Window) {
        let track = self.current_track();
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

    /// "Hey, buddy." Over the music, from clicking the wolf at the top left
    /// five times in a row.
    pub(crate) fn poke_wolf(&mut self) {
        let now = Instant::now();
        let (count, last) = self.wolf_pokes;
        let count = if last.is_some_and(|at| now - at <= BUDDY_GAP) {
            count + 1
        } else {
            1
        };
        if count < BUDDY_CLICKS {
            self.wolf_pokes = (count, Some(now));
            return;
        }
        self.wolf_pokes = (0, None);
        if self.ensure_engine()
            && let Some(engine) = &self.engine
        {
            let _ = engine.play_effect(BUDDY);
        }
    }

    fn ensure_engine(&mut self) -> bool {
        if self.engine.is_some() {
            return true;
        }
        match AudioEngine::new(self.settings.output_device.as_deref()) {
            Ok(engine) => {
                engine.set_volume(self.settings.volume);
                self.engine = Some(engine);
                true
            }
            Err(err) => {
                self.notices.problem(format!("{err:#}"));
                false
            }
        }
    }

    /// If the next song has started by itself, show it. Returns whether it had.
    fn catch_up_gapless(&mut self, cx: &mut Context<Self>) -> bool {
        let started = self.engine.as_ref();
        let Some(transition) = started.and_then(AudioEngine::take_gapless_started) else {
            return false;
        };
        self.on_gapless_started(transition, cx);
        true
    }

    /// Take back the song lined up to play next, because it may not be next
    /// any more.
    pub(crate) fn cancel_gapless(&mut self) {
        self.gapless_preparing = None;
        if let Some(engine) = &self.engine {
            engine.cancel_gapless();
        }
    }

    /// Play through another output device, going on from the same place.
    pub(crate) fn switch_output_device(&mut self, device: Option<String>, cx: &mut Context<Self>) {
        if self.settings.output_device == device {
            return;
        }
        self.catch_up_gapless(cx);
        let was_paused = self.engine.as_ref().is_some_and(AudioEngine::is_paused);
        let resume_pos = self.position;
        if self.engine.is_some() {
            // The new engine starts out at the volume in the settings.
            self.settings.volume = self.volume();
        }

        self.settings.output_device = device;
        self.cancel_gapless();
        self.engine = None;

        if !self.ensure_engine() {
            self.active = false;
            cx.notify();
            return;
        }
        // A song whose file is being replaced is started again after that.
        if self.active
            && self.swapping_files == 0
            && let Some(track) = self.current_track()
        {
            let path = track.path.clone();
            let gain = self.gain_for(&path);
            if let Some(engine) = &self.engine {
                engine.mute(was_paused);
                match engine.load(&path, gain, Duration::ZERO) {
                    Ok(duration) => {
                        if duration.is_some() {
                            self.duration = duration;
                        }
                        if resume_pos > Duration::ZERO && engine.seek(resume_pos).is_ok() {
                            self.position = resume_pos;
                        }
                        if was_paused {
                            engine.pause();
                        }
                    }
                    Err(err) => {
                        self.active = false;
                        self.notices.problem(format!("{err:#}"));
                    }
                }
            }
            if let Some(engine) = &self.engine {
                engine.mute(false);
            }
        }
        cx.notify();
    }

    /// The song that should follow the playing one without a gap.
    fn gapless_target(&self) -> Option<(u64, PathBuf)> {
        if self.settings.crossfade_secs > 0.
            || self.dragging == Some(SliderKind::Seek)
            // An open file can't be replaced.
            || self.saving_tags()
        {
            return None;
        }
        if self.repeat == Repeat::One {
            return self.tracks.first().map(|t| (t.id, t.path.clone()));
        }
        self.next_index()
            .and_then(|ix| self.tracks.get(ix))
            .map(|t| (t.id, t.path.clone()))
    }

    /// Line up the next song when the playing one is about to end.
    fn maybe_prepare_gapless(&mut self, cx: &mut Context<Self>) {
        let Some(duration) = self.duration else {
            return;
        };
        if duration.saturating_sub(self.position) > Duration::from_secs(5) {
            return;
        }
        let Some((next_id, next_path)) = self.gapless_target() else {
            self.cancel_gapless();
            return;
        };
        if let Some(engine) = &self.engine {
            if engine.gapless_track_id() == Some(next_id) {
                return;
            }
            if engine.gapless_track_id().is_some() {
                engine.cancel_gapless();
            }
        }
        if self.gapless_preparing == Some(next_id) {
            return;
        }
        self.gapless_preparing = Some(next_id);
        let task = cx.background_executor().spawn({
            let path = next_path.clone();
            async move { engine::prepare_track(next_id, path) }
        });
        cx.spawn(async move |this, cx| {
            let prepared = task.await;
            this.update(cx, |this, _| {
                if this.gapless_preparing != Some(next_id) {
                    return;
                }
                // One that can't be opened stays marked, so it isn't tried
                // over and over. Playing it in turn shows what's wrong.
                let Ok(prepared) = prepared else { return };
                this.gapless_preparing = None;
                let still_wanted =
                    this.active && this.gapless_target().is_some_and(|(id, _)| id == next_id);
                if still_wanted && let Some(engine) = &this.engine {
                    engine.queue_gapless(prepared, this.gain_for(&next_path));
                }
            })
            .ok();
        })
        .detach();
    }

    /// Move the queue, song info and lyrics on to a song that started by itself.
    fn on_gapless_started(&mut self, transition: GaplessTransition, cx: &mut Context<Self>) {
        self.gapless_preparing = None;
        let same_track = self.repeat == Repeat::One
            && self
                .tracks
                .first()
                .is_some_and(|t| t.id == transition.track_id);
        if !same_track {
            let Some(ix) = self.tracks.iter().position(|t| t.id == transition.track_id) else {
                // Taken out of the queue just as it started.
                self.next(cx);
                return;
            };
            self.skip_queue_to(ix);
            self.full_view.went_back = false;
            self.meta = None;
            self.song_wait = None;
        }
        self.current = Some(0);
        self.begin_play(cx);
        self.position = self
            .engine
            .as_ref()
            .map_or(Duration::ZERO, AudioEngine::position);
        self.duration = transition
            .duration
            .or_else(|| self.tracks.first().and_then(|t| t.duration));
        self.seek_preview = None;
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        // It may have been measured since it was lined up.
        self.sync_gain();
        self.measure_loudness(cx);
        if same_track {
            self.update_lyric_line();
        } else {
            self.load_metadata(transition.track_id, transition.path, cx);
        }
        cx.notify();
    }

    /// Play queue entry `ix`. It moves to the top, and the songs above it
    /// leave the queue.
    pub(crate) fn play_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.play_index_with(ix, Duration::ZERO, cx);
        // Follow a song picked from further down to its new place.
        if ix > 1 {
            self.scroll_queue_to_current();
        }
    }

    fn play_index_with(&mut self, ix: usize, crossfade: Duration, cx: &mut Context<Self>) {
        if !self.ensure_engine() {
            cx.notify();
            return;
        }
        if ix >= self.tracks.len() {
            return;
        }
        let same_track = self.current == Some(ix);
        self.skip_queue_to(ix);
        self.play_first(same_track, crossfade, cx);
    }

    /// Play the song at the top of the queue.
    fn play_first(&mut self, same_track: bool, crossfade: Duration, cx: &mut Context<Self>) {
        let Some(track) = self.tracks.first() else {
            return;
        };
        let track_id = track.id;
        let path = track.path.clone();
        let tag_duration = track.duration;

        self.full_view.went_back = false;
        let resume_pos = self.restored_resume_pos.take().filter(|_| same_track);
        if !same_track {
            self.meta = None;
            self.song_wait = None;
        }
        let same_track = self.meta.is_some();
        self.current = Some(0);
        self.position = Duration::ZERO;
        self.shown_progress = (u64::MAX, u64::MAX, u32::MAX);
        self.seek_preview = None;
        if self.dragging == Some(SliderKind::Seek) {
            self.dragging = None;
        }
        // Going on from where it was, the lyrics are in the right place already.
        if !same_track || resume_pos.is_none() {
            self.lyrics_anim.reset();
            self.lyrics_smooth.sync();
        }

        let gain = self.gain_for(&path);
        let loaded = self.engine.as_ref().unwrap().load(&path, gain, crossfade);
        match loaded {
            Ok(duration) => {
                self.duration = duration.or(tag_duration);
                self.active = true;
                self.begin_play(cx);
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
                } else if self.meta_loading != Some(track_id) {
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
                self.end_play();
                self.meta = None;
                self.change_backdrop(None);
                self.notices.problem(format!("{err:#}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn load_metadata(&mut self, track_id: u64, path: PathBuf, cx: &mut Context<Self>) {
        if self
            .waveform
            .as_ref()
            .is_some_and(|(id, _)| *id != track_id)
        {
            self.waveform = None;
        }
        self.meta_loading = Some(track_id);
        let task = cx.background_executor().spawn({
            let path = path.clone();
            async move { metadata::read(&path) }
        });
        cx.spawn(async move |this, cx| {
            let meta = task.await;
            this.update(cx, |this, cx| {
                if this.meta_loading == Some(track_id) {
                    this.meta_loading = None;
                }
                let still_current = this
                    .current
                    .and_then(|c| this.tracks.get(c))
                    .is_some_and(|t| t.id == track_id);
                if still_current {
                    this.change_backdrop(meta.backdrop.clone());
                    this.meta = Some(meta);
                    this.lyrics_anim.reset();
                    this.lyrics_smooth.sync();
                    this.update_lyric_line();
                    this.find_missing_lyrics(cx);
                    this.go_on_to_lyrics(cx);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();

        if self.settings.waveform_seekbar || self.lyrics_editor.is_some() {
            self.ensure_waveform(cx);
        }
    }

    /// Extract the playing track's waveform envelope off-thread on demand
    /// (only when the waveform seek bar or Lyrics Editor actually needs it).
    pub(crate) fn ensure_waveform(&mut self, cx: &mut Context<Self>) {
        let Some((track_id, path)) = self
            .current
            .and_then(|c| self.tracks.get(c))
            .map(|t| (t.id, t.path.clone()))
        else {
            return;
        };
        if self
            .waveform
            .as_ref()
            .is_some_and(|(id, _)| *id == track_id)
            || self.waveform_loading == Some(track_id)
        {
            return;
        }
        self.waveform_loading = Some(track_id);
        let wf_task = cx
            .background_executor()
            .spawn(async move { waveform::extract(&path) });
        cx.spawn(async move |this, cx| {
            let wf = wf_task.await;
            this.update(cx, |this, cx| {
                if this.waveform_loading == Some(track_id) {
                    this.waveform_loading = None;
                }
                let still_current = this
                    .current
                    .and_then(|c| this.tracks.get(c))
                    .is_some_and(|t| t.id == track_id);
                if still_current && let Some(wf) = wf {
                    this.waveform = Some((track_id, wf));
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
                    let paths = self.playlist_songs(pl_ix);
                    self.play_playlist(pl_ix, &paths, 0, self.shuffle, cx);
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
                    let indices = self.view_cache.songs_of_artist(&key).to_vec();
                    if !indices.is_empty() {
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
        self.end_play();
        self.save_plays(cx);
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
        if self.settings.crossfade_secs <= 0.
            || self.repeat == Repeat::One
            || self.dragging == Some(SliderKind::Seek)
            || !self.is_playing()
        {
            return None;
        }
        let wanted = Duration::from_secs_f32(self.settings.crossfade_secs);
        playback::crossfade_due(wanted, self.duration?, self.position).filter(|_| self.has_next())
    }

    /// The queue entry after the playing one, if there is any.
    pub(crate) fn next_index(&self) -> Option<usize> {
        let ix = usize::from(self.current.is_some());
        (ix < self.tracks.len()).then_some(ix)
    }

    /// Whether [`Self::next`] would play something rather than stop.
    pub(crate) fn has_next(&self) -> bool {
        self.next_index().is_some() || (self.repeat != Repeat::Off && self.can_refill())
    }

    pub(crate) fn next(&mut self, cx: &mut Context<Self>) {
        self.advance(Duration::ZERO, cx);
    }

    /// Move on to the next song, crossfading into it unless `crossfade` is zero.
    fn advance(&mut self, crossfade: Duration, cx: &mut Context<Self>) {
        if self.tracks.is_empty() {
            return;
        }
        let ended = self.next_index().is_none();
        if ended {
            self.refill_queue(cx);
        }
        match self.next_index() {
            Some(ix) if ended && self.repeat == Repeat::Off => {
                self.skip_queue_to(ix);
                self.stop(cx);
                self.show_first(cx);
            }
            Some(ix) => self.play_index_with(ix, crossfade, cx),
            None => {
                self.skip_queue_to(self.tracks.len());
                self.stop(cx);
                self.forget_song();
            }
        }
    }

    /// Show the song at the top of the queue, ready to be played.
    fn show_first(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.tracks.first() else {
            return;
        };
        let (id, path) = (track.id, track.path.clone());
        self.duration = track.duration;
        self.full_view.went_back = false;
        self.meta = None;
        self.song_wait = None;
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        self.load_metadata(id, path, cx);
    }

    pub(crate) fn prev(&mut self, cx: &mut Context<Self>) {
        self.catch_up_gapless(cx);
        if self.active && self.position > Duration::from_secs(3) {
            self.seek_to(Duration::ZERO, cx);
            self.begin_play(cx);
            return;
        }
        self.play_previous(cx);
    }

    /// Go back to the song before, however far into this one it is.
    pub(crate) fn play_previous(&mut self, cx: &mut Context<Self>) {
        self.catch_up_gapless(cx);
        if !self.ensure_engine() {
            cx.notify();
            return;
        }
        if self.take_queue_back(cx) {
            self.play_first(false, Duration::ZERO, cx);
            self.full_view.went_back = true;
        } else if self.active {
            self.seek_to(Duration::ZERO, cx);
        } else {
            self.play_index(self.current.unwrap_or(0), cx);
        }
    }

    pub(crate) fn seek_relative(&mut self, delta_secs: i32, cx: &mut Context<Self>) {
        if self.can_seek() {
            self.seek_in_song(shift(self.live_position(), delta_secs * 1000), cx);
        }
    }

    /// Seek to `target`, or to just before the end if that's past it.
    fn seek_in_song(&mut self, target: Duration, cx: &mut Context<Self>) {
        if !self.can_seek() {
            return;
        }
        let clamped = match self.duration {
            Some(d) if d > Duration::from_millis(100) => target.min(d - Duration::from_millis(50)),
            _ => target,
        };
        self.seek_to(clamped, cx);
    }

    pub(crate) fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.shuffle = !self.shuffle;
        if self.shuffle {
            self.shuffle_queue();
        } else {
            self.unshuffle_queue();
        }
        cx.notify();
    }

    pub(crate) fn toggle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat = self.repeat.next();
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
        if self.catch_up_gapless(cx) {
            // `pos` was meant for the song that just ended.
            return;
        }
        let Some(engine) = &self.engine else { return };
        if !self.active {
            return;
        }
        match engine.seek(pos) {
            Ok(()) => {
                self.position = pos;
                self.shown_progress = (u64::MAX, u64::MAX, u32::MAX);
                self.update_lyric_line();
            }
            Err(err) => self.notices.problem(format!("{err:#}")),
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

#[cfg(test)]
mod tests {
    #[test]
    fn the_wolf_has_something_to_say() {
        let sound = rodio::Decoder::try_from(std::io::Cursor::new(super::BUDDY)).unwrap();
        assert!(sound.count() > 1000);
    }
}
