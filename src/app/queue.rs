//! What plays next: building and rearranging the queue.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui::{Context, PathPromptOptions, point, px};

use crate::{
    app::{
        MusicPlayer, play_order,
        scan::{in_parallel, worker_count},
        state::{NavView, QueueSource, Track},
    },
    audio::playback::Repeat,
    files::{collect_audio_paths, is_audio_file, is_playlist_file},
    library,
    tags::metadata,
};

/// The order of `len` rows after the `picked` ones move together to `gap`:
/// entry `n` is the old place of the row that ends up at `n`.
pub(crate) fn moved_order(len: usize, picked: &[usize], gap: usize) -> Vec<usize> {
    let gap = gap.min(len);
    let mut moving: Vec<usize> = picked.iter().copied().filter(|&ix| ix < len).collect();
    moving.sort_unstable();
    moving.dedup();
    let stays = |ix: &usize| moving.binary_search(ix).is_err();
    let mut order: Vec<usize> = (0..gap).filter(stays).collect();
    let after: Vec<usize> = (gap..len).filter(stays).collect();
    order.extend(moving);
    order.extend(after);
    order
}

pub(crate) fn reorder<T>(items: &mut Vec<T>, order: &[usize]) {
    let mut old: Vec<Option<T>> = items.drain(..).map(Some).collect();
    items.extend(order.iter().filter_map(|&ix| old[ix].take()));
}

pub(crate) fn this_queue_matches<'a>(
    tracks: &'a mut [Track],
    path: &'a Path,
) -> impl Iterator<Item = &'a mut Track> {
    tracks.iter_mut().filter(move |t| t.path == path)
}

/// How many times in a row the Previous button can go back.
const HISTORY_LIMIT: usize = 500;
/// Maximum total tracks retained across history entries (while always keeping
/// at least the most recent entry).
const HISTORY_TRACK_LIMIT: usize = 10_000;

/// What the queue starts over with once it's used up, as of `queue_rev`.
pub(crate) struct StartsOver {
    queue_rev: u64,
    song: Option<Track>,
}

impl MusicPlayer {
    /// Change the queue, keeping a drag on the song it started on.
    pub(crate) fn change_queue<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        let dragged = self
            .drag
            .as_ref()
            .filter(|_| self.nav == NavView::Queue)
            .and_then(|d| self.tracks.get(d.from))
            .map(|t| t.id);
        let result = change(self);
        self.queue_rev = self.queue_rev.wrapping_add(1);
        self.cancel_gapless();
        if let Some(id) = dragged {
            match (&mut self.drag, self.tracks.iter().position(|t| t.id == id)) {
                (Some(drag), Some(ix)) => drag.from = ix,
                _ => self.drag = None,
            }
        }
        result
    }

    /// Move entry `ix` to the top, taking the songs above it out of the queue.
    pub(crate) fn skip_queue_to(&mut self, ix: usize) {
        let above = self.change_queue(|this| play_order::skip_to(&mut this.tracks, ix));
        self.remember(above);
        self.current = (!self.tracks.is_empty()).then_some(0);
    }

    fn remember(&mut self, above: Vec<Track>) {
        if above.is_empty() {
            return;
        }
        self.history.push_back(above);
        while self.history.len() > HISTORY_LIMIT {
            self.history.pop_front();
        }
        let mut total: usize = self.history.iter().map(Vec::len).sum();
        while self.history.len() > 1 && total > HISTORY_TRACK_LIMIT {
            if let Some(dropped) = self.history.pop_front() {
                total -= dropped.len();
            }
        }
    }

    /// Return the queue to how it was before the last move to another song.
    /// Returns whether there was one.
    pub(crate) fn take_queue_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(mut above) = self.history.pop_back() else {
            return false;
        };
        // Their tags may have been read or edited since.
        for track in &mut above {
            if let Some(&lib_ix) = self.library_by_path.get(&track.path) {
                *track = Track {
                    transient: track.transient,
                    by_hand: track.by_hand,
                    ..Track::from_library(track.id, &self.library_tracks[lib_ix])
                };
            }
        }
        let uncached = above
            .iter()
            .filter(|t| !t.tags_loaded)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.change_queue(|this| play_order::go_back(&mut this.tracks, above));
        self.current = Some(0);
        self.load_queue_tags(uncached, cx);
        true
    }

    /// Begin the queue at entry `ix`. Shuffled, the other songs all follow.
    /// Otherwise the ones above count as played.
    pub(crate) fn start_queue_at(&mut self, ix: usize) {
        if self.shuffle {
            self.tracks.swap(0, ix);
            self.shuffle_queue();
        } else {
            let from = ix.saturating_sub(HISTORY_LIMIT);
            let above = self.tracks.drain(..ix).skip(from);
            self.history.extend(above.map(|t| vec![t]));
        }
        self.current = Some(0);
        self.queue_rev = self.queue_rev.wrapping_add(1);
    }

    pub(crate) fn shuffle_queue(&mut self) {
        self.change_queue(|this| play_order::shuffle_rest(&mut this.tracks, &mut this.rng));
    }

    pub(crate) fn unshuffle_queue(&mut self) {
        let list = self.source_songs();
        let next_row = self.next_source_row(&list);
        self.change_queue(|this| play_order::unshuffle_rest(&mut this.tracks, &list, next_row));
    }

    /// The row of `list` after the last one that played, other than by hand.
    fn next_source_row(&self, list: &[PathBuf]) -> usize {
        let played = self.history.iter().rev().filter_map(|above| above.first());
        self.tracks
            .first()
            .into_iter()
            .chain(played)
            .filter(|t| !t.by_hand)
            .find_map(|t| list.iter().position(|p| *p == t.path))
            .map_or(0, |row| row + 1)
    }

    /// A song taken out of the queue shouldn't return when going back, unless
    /// it's one that played.
    fn forget_queued(&mut self, id: u64) {
        for above in &mut self.history {
            let mut first = true;
            above.retain(|t| std::mem::take(&mut first) || t.id != id);
        }
    }

    /// The songs the queue was started from, as they are now.
    fn source_songs(&self) -> Vec<PathBuf> {
        match &self.queue_source {
            QueueSource::Songs(paths) => paths.clone(),
            QueueSource::Playlist(ix) => self.playlist_songs(*ix),
            QueueSource::Favorites => {
                let mut songs: Vec<usize> = (0..self.library_tracks.len())
                    .filter(|&ix| {
                        let path = &self.library_tracks[ix].path;
                        self.library_store.favorites.contains(path)
                    })
                    .collect();
                library::sort_track_indices(
                    &self.library_tracks,
                    &mut songs,
                    self.settings.song_sort,
                    self.settings.song_sort_asc,
                );
                songs
                    .into_iter()
                    .map(|ix| self.library_tracks[ix].path.clone())
                    .collect()
            }
        }
    }

    pub(crate) fn can_refill(&self) -> bool {
        match &self.queue_source {
            QueueSource::Songs(paths) => !paths.is_empty(),
            _ => !self.source_songs().is_empty(),
        }
    }

    /// Fill the queue again from what it was started from, if that has songs.
    pub(crate) fn refill_queue(&mut self, cx: &mut Context<Self>) {
        let songs = self.source_songs();
        let first = self.tracks.len();
        let last_played = self.playing_track_path();
        let starts_over = self.starts_over.take();
        let expected = starts_over
            .filter(|next| next.queue_rev == self.queue_rev)
            .and_then(|next| next.song);
        self.add_queue_paths(songs, false, cx);
        if !self.shuffle {
            return;
        }
        let added = &mut self.tracks[first..];
        self.rng.shuffle(added);
        // Not the song that just played, unless it's the only one.
        let next = expected
            .and_then(|song| added.iter().position(|t| t.path == song.path))
            .or_else(|| {
                added
                    .iter()
                    .position(|t| Some(&t.path) != last_played.as_ref())
            });
        if let Some(next) = next {
            added.swap(0, next);
        }
    }

    /// The song that comes after the last one in the queue, if it starts over then.
    /// [`Self::refill_queue`] keeps to it.
    pub(crate) fn starts_over_with(&mut self) -> Option<&Track> {
        if self.next_index().is_some() || self.repeat == Repeat::Off {
            return None;
        }
        let queue_rev = self.queue_rev;
        if self
            .starts_over
            .as_ref()
            .is_none_or(|next| next.queue_rev != queue_rev)
        {
            let mut songs = self.source_songs();
            if self.shuffle && songs.len() > 1 {
                let playing = self.playing_track_path();
                let mut others = songs.clone();
                others.retain(|path| Some(path) != playing.as_ref());
                if !others.is_empty() {
                    songs = vec![others.swap_remove(self.rng.below(others.len()))];
                }
            }
            let first = songs.into_iter().next();
            let song = first.map(|path| self.make_queue_track(path));
            self.starts_over = Some(StartsOver { queue_rev, song });
        }
        self.starts_over.as_ref()?.song.as_ref()
    }

    /// Nothing is loaded any more: clear what was shown about the song.
    pub(crate) fn forget_song(&mut self) {
        self.meta = None;
        self.duration = None;
        self.change_backdrop(None);
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
    }

    /// Carry a new playlist order over to the songs still in the queue, if
    /// they were in the playlist's order `before`.
    pub(crate) fn follow_playlist_order(&mut self, before: &[PathBuf]) {
        let mut in_order = self.tracks.clone();
        let next_row = self.next_source_row(before);
        play_order::unshuffle_rest(&mut in_order, before, next_row);
        let followed = in_order
            .iter()
            .map(|t| t.id)
            .eq(self.tracks.iter().map(|t| t.id));
        if followed && !self.shuffle {
            self.unshuffle_queue();
        }
    }

    fn apply_order(&mut self, order: &[usize]) {
        reorder(&mut self.tracks, order);
        self.current = self
            .current
            .and_then(|c| order.iter().position(|&ix| ix == c));
    }

    /// Append a newly favorited or added playlist song to the active queue so
    /// live playback picks it up immediately. Shuffled, it goes anywhere.
    pub(crate) fn append_live_queue_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let track = self.make_queue_track(path);
        let need_tags = (!track.tags_loaded).then(|| (track.id, track.path.clone()));
        let last = self.tracks.len();
        let ix = if self.shuffle {
            let first = play_order::hand_added_end(&self.tracks);
            first + self.rng.below(last - first + 1)
        } else {
            last
        };
        self.change_queue(|this| this.tracks.insert(ix, track));
        if self.current.is_none() {
            self.current = Some(0);
        }
        if let Some(item) = need_tags {
            self.load_queue_tags(vec![item], cx);
        }
    }

    /// Remove a track from the live queue when unfavorited or deleted from the
    /// currently playing playlist. If it's the song playing now, it finishes.
    pub(crate) fn remove_live_queue_path(&mut self, path: &Path) {
        let non_current_ix = self
            .tracks
            .iter()
            .enumerate()
            .position(|(i, t)| !t.transient && t.path == path && self.current != Some(i));
        if let Some(ix) = non_current_ix {
            let removed = self.change_queue(|this| this.tracks.remove(ix));
            self.forget_queued(removed.id);
            if let Some(c) = self.current
                && ix < c
            {
                self.current = Some(c - 1);
            }
        } else if let Some(cur) = self.current
            && self
                .tracks
                .get(cur)
                .is_some_and(|t| !t.transient && t.path == path)
        {
            self.tracks[cur].transient = true;
        }
    }

    fn make_queue_track(&mut self, path: PathBuf) -> Track {
        let id = self.next_track_id;
        self.next_track_id += 1;
        if let Some(&lib_ix) = self.library_by_path.get(&path) {
            Track::from_library(id, &self.library_tracks[lib_ix])
        } else {
            Track::new(id, path)
        }
    }

    pub(crate) fn play_visible_library(&mut self, shuffle: bool, cx: &mut Context<Self>) {
        self.ensure_view_cache();
        if !matches!(self.nav, NavView::History(_)) {
            self.ensure_songs_cache();
        }
        let visible = self.cached_visible_song_arc();
        if visible.is_empty() {
            return;
        }
        if self.nav == NavView::Favorites {
            self.play_favorites_list(&visible, 0, shuffle, cx);
        } else if shuffle {
            self.shuffle_library_list(&visible, cx);
        } else {
            self.play_library_list(&visible, 0, cx);
        }
    }

    pub(crate) fn play_favorites_list(
        &mut self,
        lib_indices: &[usize],
        start_row: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        // A search plays just what it found.
        let source = if self.search_query.trim().is_empty() {
            QueueSource::Favorites
        } else {
            QueueSource::Songs(paths.clone())
        };
        self.replace_queue_and_play(paths, start_row, shuffle, source, cx);
    }

    pub(crate) fn play_library_list(
        &mut self,
        lib_indices: &[usize],
        start_row: usize,
        cx: &mut Context<Self>,
    ) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        let source = QueueSource::Songs(paths.clone());
        self.replace_queue_and_play(paths, start_row, false, source, cx);
    }

    pub(crate) fn shuffle_library_list(&mut self, lib_indices: &[usize], cx: &mut Context<Self>) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        let source = QueueSource::Songs(paths.clone());
        self.replace_queue_and_play(paths, 0, true, source, cx);
    }

    pub(crate) fn play_playlist(
        &mut self,
        pl_ix: usize,
        paths: &[PathBuf],
        start_ix: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let whole = self.playlist_songs(pl_ix) == paths;
        // A search plays just what it found.
        let source = if whole {
            QueueSource::Playlist(pl_ix)
        } else {
            QueueSource::Songs(paths.to_vec())
        };
        self.replace_queue_and_play(paths.to_vec(), start_ix, shuffle, source, cx);
    }

    /// Play the playlist page's songs from the top, or shuffled. Like its
    /// rows, this follows the filter typed in the search box.
    pub(crate) fn play_open_playlist(
        &mut self,
        pl_ix: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(paths) = self.open_playlist(pl_ix).map(|c| c.visible_paths.clone()) {
            self.play_playlist(pl_ix, &paths, 0, shuffle, cx);
        }
    }

    /// Play just these songs, replacing the queue.
    pub(crate) fn play_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let source = QueueSource::Songs(paths.clone());
        self.replace_queue_and_play(paths, 0, false, source, cx);
    }

    pub(crate) fn play_single_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let next = usize::from(self.current.is_some());
        match self.tracks.iter().position(|t| t.path == path) {
            Some(ix) if ix <= next => self.play_index(ix, cx),
            // Bring it up, so the songs above it stay in the queue.
            Some(ix) => {
                self.play_next(ix, cx);
                self.play_index(next, cx);
            }
            None => {
                let inserted = self.queue_path_next(path, cx);
                self.play_index(inserted, cx);
            }
        }
    }

    fn replace_queue_and_play(
        &mut self,
        paths: Vec<PathBuf>,
        start_ix: usize,
        force_shuffle: bool,
        source: QueueSource,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.queue_scan_gen += 1;
        self.queue_rev = self.queue_rev.wrapping_add(1);
        self.queue_source = source;
        self.tracks.clear();
        self.history.clear();
        self.drag = None;
        for path in paths {
            let track = self.make_queue_track(path);
            self.tracks.push(track);
        }
        let uncached: Vec<(u64, PathBuf)> = self
            .tracks
            .iter()
            .filter(|t| !t.tags_loaded)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.load_queue_tags(uncached, cx);

        if force_shuffle {
            self.shuffle = true;
        }
        let first = if force_shuffle {
            self.rng.below(self.tracks.len())
        } else {
            start_ix.min(self.tracks.len() - 1)
        };
        self.start_queue_at(first);
        // Not playing yet, so the last song's details don't stay up.
        self.current = None;
        self.play_index(0, cx);
        self.scroll_queue_to_current();
    }

    pub(crate) fn enqueue_library_indices(
        &mut self,
        lib_indices: &[usize],
        cx: &mut Context<Self>,
    ) {
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        self.enqueue_paths(paths, cx);
    }

    /// Add tracks to the user's "Up next" queue so they play in order right
    /// after the current song (and any previously queued tracks), even when
    /// Shuffle is enabled or a large Library queue is loaded.
    pub(crate) fn enqueue_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let was_empty = self.tracks.is_empty();
        let first = play_order::hand_added_end(&self.tracks);
        let mut uncached = Vec::new();
        for (insert_at, path) in (first..).zip(paths) {
            let mut t = self.make_queue_track(path);
            t.transient = !was_empty;
            t.by_hand = !was_empty;
            let id = t.id;
            if !t.tags_loaded {
                uncached.push((id, t.path.clone()));
            }
            self.tracks.insert(insert_at, t);
        }
        if was_empty && self.current.is_none() {
            self.current = Some(0);
        }
        self.queue_rev = self.queue_rev.wrapping_add(1);
        self.load_queue_tags(uncached, cx);
        cx.notify();
    }

    /// Insert a track directly after the currently playing song and mark it to
    /// play very next. Returns the inserted index in `self.tracks`.
    pub(crate) fn queue_path_next(&mut self, path: PathBuf, cx: &mut Context<Self>) -> usize {
        let had_current = self.current.is_some();
        let insert_at = self.current.map_or(0, |c| (c + 1).min(self.tracks.len()));
        let mut track = self.make_queue_track(path);
        track.transient = had_current;
        track.by_hand = had_current;
        let id = track.id;
        let need_tags = (!track.tags_loaded).then(|| (id, track.path.clone()));
        self.tracks.insert(insert_at, track);
        self.queue_rev = self.queue_rev.wrapping_add(1);
        if !had_current {
            self.current = Some(insert_at);
        }
        if let Some(item) = need_tags {
            self.load_queue_tags(vec![item], cx);
        }
        cx.notify();
        insert_at
    }

    pub(crate) fn add_queue_paths(
        &mut self,
        paths: Vec<PathBuf>,
        had_input: bool,
        cx: &mut Context<Self>,
    ) {
        let before = self.tracks.len();
        for path in paths {
            let t = self.make_queue_track(path);
            self.tracks.push(t);
        }
        let added = self.tracks.len() - before;
        if added > 0 {
            self.queue_rev = self.queue_rev.wrapping_add(1);
        }
        if added == 0 && had_input {
            self.notices.problem("No supported audio files found.");
        }
        let new_items = self.tracks[before..]
            .iter()
            .filter(|t| !t.tags_loaded)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.load_queue_tags(new_items, cx);
    }

    /// The song playing, or the one that Play would start.
    pub(crate) fn current_track(&self) -> Option<&Track> {
        self.tracks.get(self.current?)
    }

    fn load_queue_tags(&mut self, items: Vec<(u64, PathBuf)>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let scan_gen = self.queue_scan_gen;
        let workers = worker_count();
        cx.spawn(async move |this, cx| {
            for batch in items.chunks(workers * 16) {
                let read = |(id, path): (u64, PathBuf)| (id, metadata::read_basic(&path));
                let mut results: HashMap<_, _> = in_parallel(cx, batch, workers, read)
                    .await
                    .into_iter()
                    .collect();

                let keep_going = this.update(cx, |this, cx| {
                    if this.queue_scan_gen != scan_gen {
                        return false;
                    }
                    for (ix, track) in this.tracks.iter_mut().enumerate() {
                        if let Some(tags) = results.remove(&track.id) {
                            track.apply_tags(&tags);
                            if this.current == Some(ix)
                                && this.duration.is_none()
                                && track.duration.is_some()
                            {
                                this.duration = track.duration;
                            }
                        }
                    }
                    cx.notify();
                    true
                });
                if !matches!(keep_going, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn prompt_add(&mut self, directories: bool, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: true,
            prompt: Some(
                if directories {
                    "Add folder"
                } else {
                    "Add files"
                }
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                this.update(cx, |this, cx| {
                    this.ingest_user_paths(paths, cx);
                })
                .ok();
            }
        })
        .detach();
    }

    /// Handle files/folders added via "Add files" or dropped from Explorer:
    /// directories become watched Library folders, standalone files are added
    /// to the Library (and to the Queue if currently viewing Queue). M3U files
    /// become playlists.
    pub(crate) fn ingest_user_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let (lists, paths): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| is_playlist_file(p));
        if !lists.is_empty() {
            self.import_playlists(lists, cx);
        }
        if paths.is_empty() {
            return;
        }
        let on_queue = self.nav == NavView::Queue;
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for p in paths {
            if p.is_dir() {
                dirs.push(p);
            } else {
                files.push(p);
            }
        }

        let mut lib_changed = false;
        for dir in &dirs {
            if !self.library_store.folders.contains(dir) {
                self.library_store.folders.push(dir.clone());
                lib_changed = true;
            }
        }
        let mut valid_files = Vec::new();
        for f in &files {
            if f.is_file() && is_audio_file(f) {
                valid_files.push(f.clone());
                if !self.library_store.standalone_files.contains(f) {
                    self.library_store.standalone_files.push(f.clone());
                    lib_changed = true;
                }
            }
        }

        if dirs.is_empty() && valid_files.is_empty() {
            self.notices.problem("No supported audio files found.");
            cx.notify();
            return;
        }

        if lib_changed {
            self.library_dirty = true;
            self.rescan_library(cx);
        }

        if on_queue {
            let to_scan = dirs.into_iter().chain(valid_files).collect::<Vec<_>>();
            cx.spawn(async move |this, cx| {
                let audio = cx
                    .background_executor()
                    .spawn(async move {
                        let mut out = Vec::new();
                        for p in to_scan {
                            collect_audio_paths(&p, &mut out, 0);
                        }
                        out
                    })
                    .await;
                this.update(cx, |this, cx| {
                    let had = !this.tracks.is_empty();
                    this.add_queue_paths(audio, true, cx);
                    if !had && !this.tracks.is_empty() && this.current.is_none() {
                        this.current = Some(0);
                    }
                    if this.shuffle {
                        this.shuffle_queue();
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        } else if self.tracks.is_empty() && !valid_files.is_empty() {
            // Also queue dropped files if nothing was queued yet.
            self.enqueue_paths(valid_files, cx);
        }
        cx.notify();
    }

    pub(crate) fn clear_playlist(&mut self, cx: &mut Context<Self>) {
        self.stop(cx);
        self.queue_scan_gen += 1;
        self.queue_rev = self.queue_rev.wrapping_add(1);
        self.queue_source = QueueSource::default();
        self.tracks.clear();
        self.current = None;
        self.duration = None;
        self.meta = None;
        self.change_backdrop(None);
        self.context_menu = None;
        self.drag = None;
        self.history.clear();
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        self.playlist_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.playlist_smooth.sync();
        cx.notify();
    }

    pub(crate) fn remove_track(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tracks.len() {
            return;
        }
        let removed = self.change_queue(|this| this.tracks.remove(ix));
        self.forget_queued(removed.id);
        match self.current {
            Some(c) if c == ix => {
                self.stop(cx);
                self.forget_song();
                self.current = (!self.tracks.is_empty()).then(|| ix.min(self.tracks.len() - 1));
            }
            Some(c) if c > ix => self.current = Some(c - 1),
            _ => {}
        }
        if self.tracks.is_empty() {
            // Emptied by hand, so it's meant to stay empty.
            self.queue_source = QueueSource::default();
        }
        cx.notify();
    }

    pub(crate) fn play_next(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.current == Some(ix) {
            return;
        }
        let Some(track) = self.tracks.get_mut(ix) else {
            return;
        };
        track.by_hand = true;
        self.queue_rev = self.queue_rev.wrapping_add(1);
        let gap = self.current.map_or(0, |c| c + 1);
        self.move_track(ix, gap, cx);
        cx.notify();
    }

    fn move_track(&mut self, from: usize, gap: usize, cx: &mut Context<Self>) {
        self.move_tracks(&[from], gap, cx);
    }

    /// Move queue entries, together, to the gap before entry `gap`.
    pub(crate) fn move_tracks(&mut self, picked: &[usize], gap: usize, cx: &mut Context<Self>) {
        // The playing song stays on top.
        let first = usize::from(self.current.is_some());
        let picked: Vec<usize> = picked.iter().copied().filter(|&ix| ix >= first).collect();
        let order = moved_order(self.tracks.len(), &picked, gap.max(first));
        if order.is_sorted() {
            return;
        }
        self.change_queue(|this| this.apply_order(&order));
        if let Some(start) = order.iter().position(|ix| picked.contains(ix)) {
            play_order::mark_moved(&mut self.tracks, start..start + picked.len());
        }
        self.context_menu = None;
        cx.notify();
    }

    /// The queue entries the search box lets through.
    pub(crate) fn visible_queue_indices(&self) -> Vec<usize> {
        let query = self.search_query.trim();
        if query.is_empty() {
            return (0..self.tracks.len()).collect();
        }
        let terms: Vec<&str> = query.split_whitespace().collect();
        let has = |text: &Option<gpui::SharedString>, term: &str| {
            text.as_deref()
                .is_some_and(|t| crate::library::contains_ignore_case(t, term))
        };
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                terms.iter().all(|term| {
                    crate::library::contains_ignore_case(&t.title, term)
                        || has(&t.artist, term)
                        || has(&t.album, term)
                })
            })
            .map(|(ix, _)| ix)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_one_row_puts_it_in_the_gap() {
        assert_eq!(moved_order(5, &[1], 4), [0, 2, 3, 1, 4]);
        assert_eq!(moved_order(5, &[3], 0), [3, 0, 1, 2, 4]);
        // Either side of itself is where it already is.
        assert!(moved_order(5, &[2], 2).is_sorted());
        assert!(moved_order(5, &[2], 3).is_sorted());
    }

    #[test]
    fn moving_several_rows_keeps_their_order() {
        assert_eq!(moved_order(6, &[4, 0], 3), [1, 2, 0, 4, 3, 5]);
        assert_eq!(moved_order(6, &[1, 2, 5], 6), [0, 3, 4, 1, 2, 5]);
        assert_eq!(moved_order(6, &[4, 5], 0), [4, 5, 0, 1, 2, 3]);
    }

    #[test]
    fn moving_rows_never_loses_any() {
        let len = 6;
        for mask in 0..1usize << len {
            let picked: Vec<usize> = (0..len).filter(|ix| mask >> ix & 1 == 1).collect();
            for gap in 0..=len {
                let mut items: Vec<usize> = (0..len).collect();
                reorder(&mut items, &moved_order(len, &picked, gap));
                items.sort_unstable();
                assert_eq!(items, (0..len).collect::<Vec<_>>());
            }
        }
    }
}
