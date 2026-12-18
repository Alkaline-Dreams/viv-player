//! What plays next: building and rearranging the queue.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui::{Context, PathPromptOptions, point, px};

use crate::{
    app::{
        MusicPlayer,
        scan::worker_count,
        state::{NavView, QueueSource, Track},
    },
    files::{collect_audio_paths, is_audio_file},
    lyrics::backdrop::LyricsBackdrop,
    settings::palette,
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

impl MusicPlayer {
    /// Append a newly favorited or added playlist song to the active queue so
    /// live playback and shuffle pick it up immediately.
    pub(crate) fn append_live_queue_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let track = self.make_queue_track(path);
        let need_tags = (!track.tags_loaded).then(|| (track.id, track.path.clone()));
        self.tracks.push(track);
        if self.current.is_none() {
            self.current = Some(0);
        }
        if let Some(item) = need_tags {
            self.load_queue_tags(vec![item], cx);
        }
    }

    /// Remove a track from the live queue when unfavorited or deleted from the
    /// currently playing playlist (if it is currently playing, mark it
    /// transient so it finishes smoothly and drops when playback advances).
    pub(crate) fn remove_live_queue_path(&mut self, path: &Path) {
        let non_current_ix = self
            .tracks
            .iter()
            .enumerate()
            .position(|(i, t)| !t.transient && t.path == path && self.current != Some(i));
        if let Some(ix) = non_current_ix {
            let removed_id = self.tracks[ix].id;
            self.up_next_queue.retain(|&id| id != removed_id);
            self.history.retain(|&id| id != removed_id);
            self.forward.retain(|&id| id != removed_id);
            self.tracks.remove(ix);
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
        self.ensure_songs_cache();
        let visible = self.cached_visible_song_indices().to_vec();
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
        self.replace_queue_and_play(paths, start_row, shuffle, QueueSource::Favorites, cx);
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
        self.replace_queue_and_play(paths, start_row, false, QueueSource::None, cx);
    }

    pub(crate) fn shuffle_library_list(&mut self, lib_indices: &[usize], cx: &mut Context<Self>) {
        if lib_indices.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = lib_indices
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|t| t.path.clone()))
            .collect();
        self.replace_queue_and_play(paths, 0, true, QueueSource::None, cx);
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
        self.replace_queue_and_play(
            paths.to_vec(),
            start_ix,
            shuffle,
            QueueSource::Playlist(pl_ix),
            cx,
        );
    }

    /// Play the playlist page's songs from the top, or shuffled. Like its
    /// rows, this follows the filter typed in the search box.
    pub(crate) fn play_open_playlist(
        &mut self,
        pl_ix: usize,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(paths) = self
            .view_cache
            .playlist
            .as_ref()
            .filter(|c| c.pl_ix == pl_ix)
            .map(|c| c.visible_paths.clone())
        {
            self.play_playlist(pl_ix, &paths, 0, shuffle, cx);
        }
    }

    /// Play just these songs, replacing the queue.
    pub(crate) fn play_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.replace_queue_and_play(paths, 0, false, QueueSource::None, cx);
    }

    pub(crate) fn play_single_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(ix) = self.tracks.iter().position(|t| t.path == path) {
            self.play_index(ix, cx);
        } else {
            let inserted = self.queue_path_next(path, cx);
            self.play_index(inserted, cx);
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
        self.queue_source = source;
        self.tracks.clear();
        self.history.clear();
        self.forward.clear();
        self.up_next_queue.clear();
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
        self.current = None;
        self.play_index(first, cx);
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
        // Insert right after the current track and any existing Up Next items.
        let mut insert_at = if was_empty {
            0
        } else {
            let mut after = self.current.map_or(self.tracks.len(), |c| c + 1);
            for &id in &self.up_next_queue {
                if let Some(pos) = self.tracks.iter().position(|t| t.id == id) {
                    after = after.max(pos + 1);
                }
            }
            after.min(self.tracks.len())
        };

        let mut uncached = Vec::new();
        for path in paths {
            let mut t = self.make_queue_track(path);
            t.transient = !was_empty;
            let id = t.id;
            if !t.tags_loaded {
                uncached.push((id, t.path.clone()));
            }
            self.tracks.insert(insert_at, t);
            if let Some(c) = self.current
                && insert_at <= c
            {
                self.current = Some(c + 1);
            }
            if !was_empty {
                self.up_next_queue.push(id);
            }
            insert_at += 1;
        }
        if was_empty && self.current.is_none() {
            self.current = Some(0);
        }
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
        let id = track.id;
        let need_tags = (!track.tags_loaded).then(|| (id, track.path.clone()));
        self.tracks.insert(insert_at, track);
        if !had_current {
            self.current = Some(insert_at);
        } else {
            self.up_next_queue.insert(0, id);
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
        if added == 0 {
            if had_input && self.status.is_none() {
                self.status = Some("No supported audio files found.".into());
            }
        } else if self.engine.is_some() {
            self.status = None;
        }
        let new_items = self.tracks[before..]
            .iter()
            .filter(|t| !t.tags_loaded)
            .map(|t| (t.id, t.path.clone()))
            .collect();
        self.load_queue_tags(new_items, cx);
    }

    fn load_queue_tags(&mut self, items: Vec<(u64, PathBuf)>, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let scan_gen = self.queue_scan_gen;
        let workers = worker_count();
        cx.spawn(async move |this, cx| {
            let batch_size = workers * 16;
            for super_batch in items.chunks(batch_size) {
                let sub_size = super_batch.len().div_ceil(workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|(id, p)| (id, metadata::read_basic(&p)))
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut results = HashMap::with_capacity(super_batch.len());
                for task in tasks {
                    for (id, tags) in task.await {
                        results.insert(id, tags);
                    }
                }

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
    /// to the Library (and to the Queue if currently viewing Queue).
    pub(crate) fn ingest_user_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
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
            self.status = Some("No supported audio files found.".into());
            cx.notify();
            return;
        }
        if self.engine.is_some() {
            self.status = None;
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
        self.queue_source = QueueSource::None;
        self.tracks.clear();
        self.current = None;
        self.duration = None;
        self.meta = None;
        self.lyrics_bg
            .set_backdrop(LyricsBackdrop::from_accent(palette().accent));
        self.context_menu = None;
        self.drag = None;
        self.history.clear();
        self.forward.clear();
        self.up_next_queue.clear();
        self.lyrics_anim.reset();
        self.lyrics_smooth.sync();
        self.playlist_scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        self.playlist_smooth.sync();
        if self.engine.is_some() {
            self.status = None;
        }
        cx.notify();
    }

    pub(crate) fn remove_track(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.tracks.len() {
            return;
        }
        let removed_id = self.tracks[ix].id;
        self.up_next_queue.retain(|&id| id != removed_id);
        self.history.retain(|&id| id != removed_id);
        self.forward.retain(|&id| id != removed_id);
        self.tracks.remove(ix);
        match self.current {
            Some(c) if c == ix => {
                self.stop(cx);
                self.meta = None;
                self.duration = None;
                self.lyrics_bg
                    .set_backdrop(LyricsBackdrop::from_accent(palette().accent));
                self.lyrics_anim.reset();
                self.lyrics_smooth.sync();
                self.current = (!self.tracks.is_empty()).then(|| ix.min(self.tracks.len() - 1));
            }
            Some(c) if c > ix => self.current = Some(c - 1),
            _ => {}
        }
        cx.notify();
    }

    pub(crate) fn play_next(&mut self, ix: usize, cx: &mut Context<Self>) {
        if self.current == Some(ix) {
            return;
        }
        let Some(id) = self.tracks.get(ix).map(|t| t.id) else {
            return;
        };
        let gap = self.current.map_or(0, |c| c + 1);
        self.up_next_queue.retain(|&q| q != id);
        self.up_next_queue.insert(0, id);
        self.move_track(ix, gap, cx);
        cx.notify();
    }

    fn move_track(&mut self, from: usize, gap: usize, cx: &mut Context<Self>) {
        self.move_tracks(&[from], gap, cx);
    }

    /// Move queue entries, together, to the gap before entry `gap`.
    pub(crate) fn move_tracks(&mut self, picked: &[usize], gap: usize, cx: &mut Context<Self>) {
        let order = moved_order(self.tracks.len(), picked, gap);
        if order.is_sorted() {
            return;
        }
        for &ix in picked {
            if let Some(track) = self.tracks.get_mut(ix) {
                track.transient = false;
            }
        }
        reorder(&mut self.tracks, &order);
        self.current = self
            .current
            .and_then(|c| order.iter().position(|&ix| ix == c));
        self.context_menu = None;
        cx.notify();
    }

    /// The queue entries the search box lets through.
    pub(crate) fn visible_queue_indices(&self) -> Vec<usize> {
        let query = self.search_query.trim().to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let has = |text: &Option<gpui::SharedString>, term: &str| {
            text.as_ref()
                .is_some_and(|t| t.to_lowercase().contains(term))
        };
        self.tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                terms.iter().all(|term| {
                    t.title.to_lowercase().contains(term)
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
