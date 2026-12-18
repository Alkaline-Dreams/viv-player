//! Reading tags and covers for the whole library in the background.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui::Context;

use crate::{
    app::{MusicPlayer, queue::this_queue_matches},
    files::{collect_audio_paths, is_audio_file},
    library::{self, CachedTags, LibraryTrack},
    tags::metadata,
};

pub(crate) fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12))
}

impl MusicPlayer {
    /// Discover all audio files in watched folders + standalone files off the
    /// UI thread, prune stale cache entries, hydrate cached tags & disk
    /// thumbnails, then scan uncached text tags and missing covers in parallel.
    pub(crate) fn rescan_library(&mut self, cx: &mut Context<Self>) {
        self.library_scan_gen += 1;
        let scan_gen = self.library_scan_gen;
        let folders = self.library_store.folders.clone();
        let standalone = self.library_store.standalone_files.clone();
        let cache_snapshot = self.library_store.tag_cache.clone();

        if folders.is_empty() && standalone.is_empty() {
            self.library_tracks.clear();
            self.library_by_path.clear();
            if !self.library_store.tag_cache.is_empty() {
                self.library_store.tag_cache.clear();
                self.library_dirty = true;
            }
            self.invalidate_view_cache();
            cx.notify();
            return;
        }

        self.scanning_library += 1;
        cx.notify();

        let workers = worker_count();

        cx.spawn(async move |this, cx| {
            let discovered = cx
                .background_executor()
                .spawn(async move {
                    let mut paths = Vec::new();
                    let mut seen = HashSet::new();
                    for folder in &folders {
                        let mut found = Vec::new();
                        collect_audio_paths(folder, &mut found, 0);
                        for p in found {
                            if seen.insert(p.clone()) {
                                paths.push(p);
                            }
                        }
                    }
                    for file in &standalone {
                        if file.is_file() && is_audio_file(file) && seen.insert(file.clone()) {
                            paths.push(file.clone());
                        }
                    }

                    // Partition into cache hits vs files that need text-tag parsing.
                    let mut initial = Vec::with_capacity(paths.len());
                    let mut uncached = Vec::new();
                    for (order, path) in paths.into_iter().enumerate() {
                        let mut track = LibraryTrack::new(path.clone(), order);
                        if let Some(cached) = cache_snapshot.get(&path)
                            && let Some(stamp) = library::file_stamp(&path)
                            && cached.matches_stamp(stamp)
                        {
                            track.apply_tags(cached.to_basic());
                            track.thumb_key = cached.thumb_key;
                            track.no_art = cached.no_art;
                        } else {
                            uncached.push(path);
                        }
                        initial.push(track);
                    }
                    (initial, uncached, seen)
                })
                .await;

            let (initial, uncached, seen) = discovered;
            let finish_scanning = |this: &gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                this.update(cx, |this, cx| {
                    this.scanning_library = this.scanning_library.saturating_sub(1);
                    this.measure_loudness(cx);
                    cx.notify();
                })
                .ok();
            };

            let installed = this.update(cx, |this, cx| {
                if this.library_scan_gen != scan_gen {
                    this.scanning_library = this.scanning_library.saturating_sub(1);
                    return false;
                }
                // Prune deleted/removed files from `tag_cache` so library.json stays compact.
                let before_cache = this.library_store.tag_cache.len();
                this.library_store.tag_cache.retain(|p, _| seen.contains(p));
                if this.library_store.tag_cache.len() != before_cache {
                    this.library_dirty = true;
                }
                this.library_store.loudness.retain(|p, _| seen.contains(p));

                let mut old_thumbs: HashMap<PathBuf, Arc<gpui::Image>> = this
                    .library_tracks
                    .drain(..)
                    .filter_map(|t| Some((t.path, t.thumb?)))
                    .collect();
                this.library_by_path.clear();
                for (ix, mut track) in initial.into_iter().enumerate() {
                    track.own_art = this.library_store.own_art.contains(&track.path);
                    if track.thumb.is_none() {
                        track.thumb = old_thumbs.remove(&track.path);
                    }
                    this.library_by_path.insert(track.path.clone(), ix);
                    this.library_tracks.push(track);
                }
                for qt in &mut this.tracks {
                    if !qt.tags_loaded
                        && let Some(&ix) = this.library_by_path.get(&qt.path)
                        && this.library_tracks[ix].tags_loaded
                    {
                        let lt = &this.library_tracks[ix];
                        qt.title = lt.title.clone();
                        qt.artist = lt.artist.clone();
                        qt.album = lt.album.clone();
                        qt.duration = lt.duration;
                        if qt.thumb.is_none() {
                            qt.thumb = lt.thumb.clone();
                        }
                        qt.tags_loaded = true;
                    }
                }
                this.invalidate_view_cache();
                cx.notify();
                true
            });
            if !matches!(installed, Ok(true)) {
                return;
            }

            // Phase 1: parallel fast text-tag + duration scan (skips cover art bytes).
            let tag_batch_size = workers * 24;
            for super_batch in uncached.chunks(tag_batch_size) {
                let sub_size = super_batch.len().div_ceil(workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|p| {
                                    let stamp = library::file_stamp(&p);
                                    let tags = metadata::read_tags_only(&p);
                                    (p, tags, stamp)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut parsed = Vec::with_capacity(super_batch.len());
                for task in tasks {
                    parsed.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        this.scanning_library = this.scanning_library.saturating_sub(1);
                        return false;
                    }
                    for (path, tags, stamp) in parsed {
                        if let Some(stamp) = stamp {
                            this.library_store
                                .tag_cache
                                .insert(path.clone(), CachedTags::from_basic(&tags, stamp));
                            this.library_dirty = true;
                        }
                        this.apply_tags_for_path(&path, tags);
                    }
                    this.invalidate_view_cache();
                    cx.notify();
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Text tags are all in: drop the "Scanning…" badge now.
            finish_scanning(&this, cx);

            // Phase 2a: hydrate thumbnails straight from the disk cache (`thumbs/<hash>.jpg`)
            // without opening any audio files or decoding/resizing cover images.
            let disk_groups: Vec<(u64, Vec<PathBuf>)> = this
                .read_with(cx, |this, _| {
                    let mut by_key: HashMap<u64, Vec<PathBuf>> = HashMap::new();
                    for track in &this.library_tracks {
                        if track.thumb.is_none()
                            && let Some(key) = track.thumb_key
                        {
                            by_key.entry(key).or_default().push(track.path.clone());
                        }
                    }
                    by_key.into_iter().collect()
                })
                .unwrap_or_default();

            let disk_batch_size = workers * 24;
            for super_batch in disk_groups.chunks(disk_batch_size) {
                let sub_size = super_batch.len().div_ceil(workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .filter_map(|(key, paths)| {
                                    let img = metadata::load_disk_thumb(key)?;
                                    Some((key, paths, img))
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut hydrated = Vec::new();
                for task in tasks {
                    hydrated.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        return false;
                    }
                    if !hydrated.is_empty() {
                        for (key, paths, thumb) in hydrated {
                            for path in paths {
                                this.apply_thumb_for_path(&path, key, thumb.clone(), false);
                            }
                        }
                        this.invalidate_view_cache();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Phase 2b: scan remaining uncached covers in parallel, grouped by
            // `(folder, album)`. If the first track of an album lacks art, fall
            // back to subsequent tracks in that album before marking it art-less.
            let (album_groups, standalone_thumbs) = this
                .read_with(cx, |this, _| {
                    let mut groups: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
                    let mut singles = Vec::new();
                    for track in &this.library_tracks {
                        if track.thumb.is_some() || track.no_art {
                            continue;
                        }
                        match (track.path.parent(), track.album.as_ref()) {
                            (Some(dir), Some(album)) if !track.own_art => {
                                groups
                                    .entry((dir.to_path_buf(), album.to_lowercase()))
                                    .or_default()
                                    .push(track.path.clone());
                            }
                            _ => singles.push(track.path.clone()),
                        }
                    }
                    let album_lists: Vec<Vec<PathBuf>> = groups.into_values().collect();
                    (album_lists, singles)
                })
                .unwrap_or_default();

            // Cap concurrent full-image decodes to 3 threads so multi-megapixel
            // embedded covers don't spike RAM by hundreds of MB on 12+ core CPUs.
            let img_workers = workers.min(3);
            let rep_batch_size = img_workers * 6;
            for super_batch in album_groups.chunks(rep_batch_size) {
                let sub_size = super_batch.len().div_ceil(img_workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|members| {
                                    // Try track 1 first; if it lacks art, check remaining members.
                                    let found = members
                                        .iter()
                                        .find_map(|p| metadata::read_thumb_with_key(p));
                                    (members, found)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut scanned = Vec::new();
                for task in tasks {
                    scanned.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        return false;
                    }
                    let mut any_thumb = false;
                    for (members, found) in scanned {
                        match found {
                            Some((key, thumb)) => {
                                any_thumb = true;
                                for path in members {
                                    this.apply_thumb_for_path(&path, key, thumb.clone(), true);
                                }
                            }
                            None => {
                                for path in members {
                                    this.mark_no_art_for_path(&path);
                                }
                            }
                        }
                    }
                    if any_thumb {
                        this.invalidate_view_cache();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Phase 2c: tracks without an album tag (singles in shared folders).
            let single_batch_size = img_workers * 8;
            for super_batch in standalone_thumbs.chunks(single_batch_size) {
                let sub_size = super_batch.len().div_ceil(img_workers).max(1);
                let tasks: Vec<_> = super_batch
                    .chunks(sub_size)
                    .map(|sub| {
                        let sub = sub.to_vec();
                        cx.background_executor().spawn(async move {
                            sub.into_iter()
                                .map(|p| {
                                    let found = metadata::read_thumb_with_key(&p);
                                    (p, found)
                                })
                                .collect::<Vec<_>>()
                        })
                    })
                    .collect();

                let mut scanned = Vec::new();
                for task in tasks {
                    scanned.extend(task.await);
                }

                let ok = this.update(cx, |this, cx| {
                    if this.library_scan_gen != scan_gen {
                        return false;
                    }
                    let mut any_thumb = false;
                    for (path, found) in scanned {
                        match found {
                            Some((key, thumb)) => {
                                any_thumb = true;
                                this.apply_thumb_for_path(&path, key, thumb, true);
                            }
                            None => this.mark_no_art_for_path(&path),
                        }
                    }
                    if any_thumb {
                        this.invalidate_view_cache();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            // Phase 2d: prune orphaned thumbnail files on disk.
            if let Ok(live_keys) = this.read_with(cx, |this, _| {
                this.library_store
                    .tag_cache
                    .values()
                    .filter_map(|c| c.thumb_key)
                    .collect::<HashSet<u64>>()
            }) {
                cx.background_executor()
                    .spawn(async move {
                        metadata::prune_disk_thumbs(&live_keys);
                    })
                    .detach();
            }
        })
        .detach();
    }

    fn apply_thumb_for_path(
        &mut self,
        path: &Path,
        key: u64,
        thumb: Arc<gpui::Image>,
        persist_key: bool,
    ) {
        if let Some(&ix) = self.library_by_path.get(path) {
            self.library_tracks[ix].thumb = Some(thumb.clone());
            self.library_tracks[ix].thumb_key = Some(key);
            self.library_tracks[ix].no_art = false;
        }
        if persist_key
            && let Some(cached) = self.library_store.tag_cache.get_mut(path)
            && (cached.thumb_key != Some(key) || cached.no_art)
        {
            cached.thumb_key = Some(key);
            cached.no_art = false;
            self.library_dirty = true;
        }
        for qt in this_queue_matches(&mut self.tracks, path) {
            if qt.thumb.is_none() {
                qt.thumb = Some(thumb.clone());
            }
        }
    }

    fn mark_no_art_for_path(&mut self, path: &Path) {
        if let Some(&ix) = self.library_by_path.get(path) {
            self.library_tracks[ix].no_art = true;
        }
        if let Some(cached) = self.library_store.tag_cache.get_mut(path)
            && (!cached.no_art || cached.thumb_key.is_some())
        {
            cached.no_art = true;
            cached.thumb_key = None;
            self.library_dirty = true;
        }
    }

    fn apply_tags_for_path(&mut self, path: &Path, tags: metadata::BasicTags) {
        for (ix, qt) in self.tracks.iter_mut().enumerate() {
            if qt.path == path {
                qt.apply_tags(&tags);
                if self.current == Some(ix) && self.duration.is_none() && qt.duration.is_some() {
                    self.duration = qt.duration;
                }
            }
        }
        if let Some(&lib_ix) = self.library_by_path.get(path) {
            self.library_tracks[lib_ix].apply_tags(tags);
        }
    }

    pub(crate) fn mark_library_dirty(&mut self) {
        self.library_dirty = true;
    }
}
