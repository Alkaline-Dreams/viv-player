//! Noting what's played for the [`history`], and what that says about the
//! songs in the library.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use gpui::Context;

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, Track},
    },
    history::{self, Play, Plays, Song, stats::Stats},
    library::SongSort,
};

/// Less of a song than this isn't worth saving, unless it's most of it.
const WORTH_SAVING: Duration = Duration::from_secs(5);
/// With more than this between two ticks, the computer was asleep.
const LONGEST_TICK: Duration = Duration::from_secs(2);

/// Played this often, a song is loved, whether or not it's a favorite.
const LOVED_PLAYS: u32 = 10;
/// Not played for this long, it's forgotten: three months.
const FORGOTTEN_AFTER_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// The song being played, as far as the history goes.
struct Listening {
    track: Track,
    /// See [`Play::started`].
    started: i64,
    heard: Duration,
    /// When that was last added to, if it was playing then.
    seen: Option<Instant>,
    counted: bool,
}

#[derive(Default)]
pub(crate) struct PlayLog {
    listening: Option<Listening>,
    /// Plays that aren't in the database yet.
    unsaved: Vec<Play>,
    saving: bool,
    /// Changes with every play that counts, and every save.
    rev: u64,
    /// When the first play was.
    began: Option<i64>,
    /// The Stats page, while it's open.
    pub(crate) stats: Option<Stats>,
    stats_request: u64,
    /// The stats have been read, even if there was nothing.
    pub(crate) stats_loaded: bool,
    /// The chart and column under the pointer.
    pub(crate) hovered_column: Option<(&'static str, usize)>,
    /// How many plays are saved, as of opening Settings.
    pub(crate) total: usize,
    /// The button that deletes them was clicked once.
    pub(crate) confirm_clear: bool,
}

fn by_plays(sort: SongSort) -> bool {
    matches!(sort, SongSort::Plays | SongSort::LastPlayed)
}

impl MusicPlayer {
    /// The song at the top of the queue starts now, from its beginning or
    /// where it was left.
    pub(crate) fn begin_play(&mut self, cx: &mut Context<Self>) {
        self.end_play();
        self.save_plays(cx);
        if self.settings.play_history
            && self.active
            && let Some(track) = self.current_track()
        {
            self.play_log.listening = Some(Listening {
                track: track.clone(),
                started: history::now_ms(),
                heard: Duration::ZERO,
                seen: None,
                counted: false,
            });
        }
    }

    /// That song is over, or won't go on.
    pub(crate) fn end_play(&mut self) {
        if let Some(listening) = self.play_log.listening.take()
            && (listening.counted || listening.heard >= WORTH_SAVING)
        {
            self.note_play(&listening);
        }
    }

    /// Called on every tick: add the time since the last to what was heard.
    /// Time that was skipped by seeking isn't in there.
    pub(crate) fn hear(&mut self, cx: &mut Context<Self>) {
        let playing = self.is_playing() && self.swapping_files == 0;
        let duration = self.duration;
        let Some(mut listening) = self.play_log.listening.take() else {
            return;
        };
        let now = Instant::now();
        let since = listening.seen.map(|seen| now - seen);
        listening.seen = playing.then_some(now);
        if playing {
            listening.heard += since.map_or(Duration::ZERO, |since| since.min(LONGEST_TICK));
        }
        // Its tags may have come in after it started.
        if !listening.track.tags_loaded
            && let Some(track) = self.tracks.iter().find(|t| t.id == listening.track.id)
        {
            listening.track = track.clone();
        }
        listening.track.duration = listening.track.duration.or(duration);
        if !listening.counted && history::counts(listening.heard, listening.track.duration) {
            listening.counted = true;
            self.note_play(&listening);
            self.count_play(&listening);
            self.save_plays(cx);
            cx.notify();
        }
        self.play_log.listening = Some(listening);
    }

    /// Have it saved with the next [`Self::save_plays`].
    fn note_play(&mut self, listening: &Listening) {
        let track = &listening.track;
        let song = match self.library_by_path.get(&track.path) {
            Some(&ix) => Song::of(&self.library_tracks[ix]),
            None => Song {
                path: track.path.clone(),
                title: track.title.clone(),
                artist: track.artist.clone(),
                album_artist: None,
                album: track.album.clone(),
                length: track.duration,
            },
        };
        let unsaved = &mut self.play_log.unsaved;
        unsaved.retain(|play| play.started != listening.started);
        unsaved.push(Play {
            song,
            started: listening.started,
            heard: listening.heard,
            counted: listening.counted,
        });
    }

    /// Show a play that just counted.
    fn count_play(&mut self, listening: &Listening) {
        self.play_log.rev += 1;
        self.play_log.began.get_or_insert(listening.started);
        if let Some(&ix) = self.library_by_path.get(&listening.track.path) {
            let plays = &mut self.library_tracks[ix].plays;
            plays.count += 1;
            plays.last = listening.started;
            self.plays_changed();
        }
    }

    fn plays_changed(&mut self) {
        self.view_cache.history_dirty = true;
        if by_plays(self.settings.song_sort) {
            self.view_cache.songs_dirty = true;
        }
        if self.settings.artist_sort.is_some_and(by_plays) {
            self.view_cache.artist_songs = None;
        }
        if let NavView::Playlist(ix) = self.nav
            && let Some(playlist) = self.library_store.playlists.get(ix)
            && playlist.sort.is_some_and(by_plays)
        {
            self.view_cache.playlist_dirty = true;
        }
    }

    pub(crate) fn save_plays(&mut self, cx: &mut Context<Self>) {
        if self.play_log.saving || self.play_log.unsaved.is_empty() {
            return;
        }
        self.play_log.saving = true;
        let plays = self.play_log.unsaved.clone();
        let task = cx.background_executor().spawn(async move {
            let result = history::save(&plays);
            (plays, result)
        });
        cx.spawn(async move |this, cx| {
            let (plays, result) = task.await;
            this.update(cx, |this, cx| {
                let log = &mut this.play_log;
                log.saving = false;
                match result {
                    Ok(()) => {
                        log.rev += 1;
                        // More may have been heard of one since.
                        log.unsaved.retain(|play| !plays.contains(play));
                        this.save_plays(cx);
                        if this.nav == NavView::Stats {
                            this.load_stats(cx);
                        }
                    }
                    // Tried again with the next one.
                    Err(err) => this.report_history(&err, cx),
                }
                this.report_damaged_history(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Before quitting. Returns what went wrong.
    pub(crate) fn save_plays_now(&mut self) -> Option<String> {
        self.end_play();
        // One being saved in the background might not finish, and saving it
        // twice does no harm.
        if self.play_log.unsaved.is_empty() {
            return None;
        }
        match history::save(&self.play_log.unsaved) {
            Ok(()) => {
                self.play_log.unsaved.clear();
                None
            }
            Err(err) => Some(format!("Couldn't save play history: {err}")),
        }
    }

    fn report_history(&mut self, err: &anyhow::Error, cx: &mut Context<Self>) {
        self.notices
            .repeated_problem(format!("Play history: {err}"), Instant::now());
        cx.notify();
    }

    fn report_damaged_history(&mut self, cx: &mut Context<Self>) {
        if history::take_damaged() {
            self.notices
                .problem("Your play history was damaged. A new one was started.");
            cx.notify();
        }
    }

    fn library_songs(&self) -> Vec<Song> {
        self.library_tracks.iter().map(Song::of).collect()
    }

    /// Look up how often the songs in the library were played.
    pub(crate) fn load_play_counts(&mut self, cx: &mut Context<Self>) {
        let rev = self.play_log.rev;
        let library = self.library_songs();
        let task = cx
            .background_executor()
            .spawn(async move { history::count_plays(&library) });
        cx.spawn(async move |this, cx| {
            let counts = task.await;
            this.update(cx, |this, cx| {
                if this.play_log.rev != rev {
                    // It may have missed the play that counted meanwhile.
                    this.load_play_counts(cx);
                    return;
                }
                match counts {
                    Ok(counts) => {
                        for track in &mut this.library_tracks {
                            track.plays = Plays::default();
                        }
                        for (path, plays) in counts.songs {
                            if let Some(&ix) = this.library_by_path.get(&path) {
                                this.library_tracks[ix].plays = plays;
                            }
                        }
                        this.play_log.began = counts.began;
                        this.plays_changed();
                        cx.notify();
                    }
                    Err(err) => this.report_history(&err, cx),
                }
                this.report_damaged_history(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Read what the Stats page shows.
    pub(crate) fn load_stats(&mut self, cx: &mut Context<Self>) {
        self.play_log.stats_request += 1;
        let request = self.play_log.stats_request;
        let (period, library) = (self.settings.stats_period, self.library_songs());
        let task = cx
            .background_executor()
            .spawn(async move { history::stats::stats(period, &library) });
        cx.spawn(async move |this, cx| {
            let stats = task.await;
            this.update(cx, |this, cx| {
                if this.play_log.stats_request != request {
                    return;
                }
                match stats {
                    Ok(stats) => {
                        this.play_log.stats = stats;
                        this.play_log.stats_loaded = true;
                    }
                    Err(err) => this.report_history(&err, cx),
                }
                this.report_damaged_history(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The Stats page was left.
    pub(crate) fn drop_stats(&mut self) {
        self.play_log.stats_request += 1;
        self.play_log.stats = None;
        self.play_log.stats_loaded = false;
        self.play_log.hovered_column = None;
    }

    pub(crate) fn count_saved_plays(&mut self, cx: &mut Context<Self>) {
        self.play_log.confirm_clear = false;
        let task = cx
            .background_executor()
            .spawn(async move { history::total() });
        cx.spawn(async move |this, cx| {
            let total = task.await;
            this.update(cx, |this, cx| {
                this.play_log.total = total.unwrap_or(0);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Delete the history, once this is called a second time to confirm.
    pub(crate) fn clear_history(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if !std::mem::replace(&mut self.play_log.confirm_clear, true) {
            return;
        }
        self.play_log.confirm_clear = false;
        self.play_log.unsaved.clear();
        // What's playing is a play from here on.
        if let Some(listening) = &mut self.play_log.listening {
            listening.started = history::now_ms();
            listening.heard = Duration::ZERO;
            listening.counted = false;
        }
        let task = cx
            .background_executor()
            .spawn(async move { history::clear() });
        cx.spawn(async move |this, cx| {
            let cleared = task.await;
            this.update(cx, |this, cx| {
                if let Err(err) = cleared {
                    this.report_history(&err, cx);
                }
                this.play_log.rev += 1;
                this.count_saved_plays(cx);
                this.load_play_counts(cx);
                if this.nav == NavView::Stats {
                    this.load_stats(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// The setting was changed.
    pub(crate) fn history_switched(&mut self, cx: &mut Context<Self>) {
        if self.settings.play_history {
            self.begin_play(cx);
            return;
        }
        self.end_play();
        self.save_plays(cx);
        // Its pages and columns are gone.
        if matches!(self.nav, NavView::History(_) | NavView::Stats) {
            self.navigate(NavView::Songs, cx);
        }
        if by_plays(self.settings.song_sort) {
            self.settings.song_sort = SongSort::Title;
            self.settings.song_sort_asc = true;
        }
        if self.settings.artist_sort.is_some_and(by_plays) {
            self.settings.artist_sort = None;
            self.settings.artist_sort_asc = true;
        }
        self.invalidate_view_cache();
    }

    /// Whether a song that's loved hasn't been played for long.
    pub(crate) fn is_forgotten(&self, ix: usize, now: i64) -> bool {
        let track = &self.library_tracks[ix];
        let loved =
            track.plays.count >= LOVED_PLAYS || self.library_store.favorites.contains(&track.path);
        // Never played means not since there's a history.
        let last = match track.plays.last {
            0 => self.play_log.began,
            last => Some(last),
        };
        loved && last.is_some_and(|last| now - last >= FORGOTTEN_AFTER_MS)
    }

    /// Play the most played songs from the one at `path` on.
    pub(crate) fn play_top_songs(&mut self, path: &PathBuf, cx: &mut Context<Self>) {
        let Some(stats) = &self.play_log.stats else {
            return;
        };
        let songs: Vec<usize> = stats
            .top_songs
            .iter()
            .filter_map(|top| self.library_by_path.get(top.song.as_ref()?).copied())
            .collect();
        let from = songs
            .iter()
            .position(|&ix| self.library_tracks[ix].path == *path);
        if let Some(from) = from {
            self.play_library_list(&songs, from, cx);
        }
    }
}
