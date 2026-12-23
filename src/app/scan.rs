//! Reading tags and covers for the whole library in the background.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui::{AsyncApp, Context, WeakEntity};

use crate::{
    app::{MusicPlayer, queue::this_queue_matches},
    files::{collect_audio_paths, file_title, is_audio_file},
    history::Plays,
    library::{self, CachedTags, LibraryTrack},
    tags::metadata,
};

pub(crate) fn worker_count() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 12))
}

/// `work` done for every one of `items` in the background, by as many `workers`
/// at once. The results are in the same order.
pub(crate) async fn in_parallel<T, R>(
    cx: &AsyncApp,
    items: &[T],
    workers: usize,
    work: fn(T) -> R,
) -> Vec<R>
where
    T: Clone + Send + 'static,
    R: Send + 'static,
{
    let share = items.len().div_ceil(workers).max(1);
    let tasks: Vec<_> = items
        .chunks(share)
        .map(|share| {
            let share = share.to_vec();
            cx.background_executor()
                .spawn(async move { share.into_iter().map(work).collect::<Vec<_>>() })
        })
        .collect();
    let mut done = Vec::with_capacity(items.len());
    for task in tasks {
        done.extend(task.await);
    }
    done
}

/// What a look through the library's folders turned up.
pub(super) struct Found {
    pub(super) paths: Vec<PathBuf>,
    /// Songs that are new, or changed since their tags were saved.
    pub(super) changed: Vec<PathBuf>,
    /// Folders that couldn't be opened, say on a drive that isn't connected.
    unreachable: Vec<PathBuf>,
}

/// Blocking: list the library's songs. Those in a folder that can't be opened
/// are taken from `saved_stamps`, so they aren't forgotten.
pub(super) fn find_songs(
    folders: &[PathBuf],
    standalone: &[PathBuf],
    saved_stamps: &HashMap<PathBuf, (u64, u64)>,
) -> Found {
    let mut paths = Vec::new();
    let mut unreachable = Vec::new();
    for folder in folders {
        if std::fs::read_dir(folder).is_ok() {
            collect_audio_paths(folder, &mut paths, 0);
        } else {
            let from = paths.len();
            paths.extend(
                saved_stamps
                    .keys()
                    .filter(|p| p.starts_with(folder))
                    .cloned(),
            );
            // The map gives them in a different order every time.
            paths[from..].sort_unstable();
            unreachable.push(folder.clone());
        }
    }
    let standalone = standalone
        .iter()
        .filter(|f| f.is_file() && is_audio_file(f));
    paths.extend(standalone.cloned());
    let mut seen = HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));

    let is_changed = |path: &&PathBuf| match saved_stamps.get(*path) {
        Some(_) if unreachable.iter().any(|dir| path.starts_with(dir)) => false,
        Some(&saved_stamp) => library::file_stamp(path).is_some_and(|s| s != saved_stamp),
        None => true,
    };
    let changed = paths.iter().filter(is_changed).cloned().collect();
    Found {
        paths,
        changed,
        unreachable,
    }
}

impl MusicPlayer {
    /// Show the songs found last time while [`Self::rescan_library`] looks
    /// for changes, which can take a while on a network drive.
    pub(crate) fn show_saved_library(&mut self, cx: &mut Context<Self>) {
        let store = &self.library_store;
        let saved = store.tag_cache.keys().filter(|path| {
            store.folders.iter().any(|dir| path.starts_with(dir))
                || store.standalone_files.contains(path)
        });
        self.set_library_songs(saved.cloned().collect());
        self.load_play_counts(cx);
        cx.spawn(async move |this, cx| {
            Self::load_saved_thumbs(&this, cx).await;
        })
        .detach();
    }

    /// Make `paths` the library, with the tags saved for them.
    fn set_library_songs(&mut self, paths: Vec<PathBuf>) {
        let mut old: HashMap<PathBuf, (Option<Arc<gpui::Image>>, Plays)> = self
            .library_tracks
            .drain(..)
            .map(|t| (t.path, (t.thumb, t.plays)))
            .collect();
        self.library_by_path.clear();
        for (ix, path) in paths.into_iter().enumerate() {
            let mut track = LibraryTrack::new(path.clone());
            if let Some(cached) = self.library_store.tag_cache.get(&path) {
                track.apply_tags(cached.to_basic());
                track.thumb_key = cached.thumb_key;
                track.no_art = cached.no_art;
            }
            track.own_art = self.library_store.own_art.contains(&path);
            (track.thumb, track.plays) = old.remove(&path).unwrap_or_default();
            self.library_tracks.push(track);
            self.library_by_path.insert(path, ix);
        }
        self.invalidate_view_cache();
    }

    /// Take songs whose files are gone out of the queue restored at startup.
    fn drop_from_queue(&mut self, gone: &HashSet<PathBuf>) {
        let current = self.current_track();
        let current = current.map(|t| (t.id, gone.contains(&t.path)));
        let active = self.active;
        self.change_queue(|this| {
            this.tracks.retain(|t| {
                !gone.contains(&t.path) || (active && current.is_some_and(|(id, _)| id == t.id))
            });
        });
        self.current = current.and_then(|(id, _)| self.tracks.iter().position(|t| t.id == id));
        if current.is_some() && self.current.is_none() {
            self.position = Duration::ZERO;
            self.duration = None;
            self.restored_resume_pos = None;
        }
    }

    /// Discover all audio files in watched folders + standalone files off the
    /// UI thread, prune stale cache entries, hydrate cached tags & disk
    /// thumbnails, then scan uncached text tags and missing covers in parallel.
    pub(crate) fn rescan_library(&mut self, cx: &mut Context<Self>) {
        self.library_scan_gen += 1;
        let scan_gen = self.library_scan_gen;
        let folders = self.library_store.folders.clone();
        self.folder_watcher.sync(&folders);
        self.folder_watcher.clear_pending();
        let standalone = self.library_store.standalone_files.clone();
        // Copy only `(mtime_secs, file_size)` stamps instead of cloning every
        // cached title/artist/album string on the UI thread.
        let saved_stamps: HashMap<PathBuf, (u64, u64)> = self
            .library_store
            .tag_cache
            .iter()
            .map(|(p, c)| (p.clone(), (c.mtime_secs, c.file_size)))
            .collect();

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
            let Found {
                paths,
                changed,
                unreachable,
            } = cx
                .background_executor()
                .spawn(async move { find_songs(&folders, &standalone, &saved_stamps) })
                .await;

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
                let seen: HashSet<&PathBuf> = paths.iter().collect();
                let mut gone = HashSet::new();
                this.library_store.tag_cache.retain(|p, _| {
                    let keep = seen.contains(p);
                    if !keep {
                        gone.insert(p.clone());
                    }
                    keep
                });
                this.library_store.loudness.retain(|p, _| seen.contains(p));
                if !gone.is_empty() {
                    this.library_dirty = true;
                    // Later scans leave the queue alone: the files may still
                    // be there after their folder is taken out of the library.
                    if scan_gen == 1 {
                        this.drop_from_queue(&gone);
                    }
                }
                this.set_library_songs(paths);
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
                cx.notify();
                true
            });
            if !matches!(installed, Ok(true)) {
                return;
            }

            // Phase 1: parallel fast text-tag + duration scan (skips cover art bytes).
            for batch in changed.chunks(workers * 24) {
                let parsed = in_parallel(cx, batch, workers, |path: PathBuf| {
                    let stamp = library::file_stamp(&path);
                    let tags = metadata::read_tags_only(&path);
                    (path, tags, stamp)
                })
                .await;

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
                        this.apply_changed_tags(&path, tags);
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
            if !changed.is_empty() {
                // New songs may be ones that were somewhere else before.
                this.update(cx, Self::load_play_counts).ok();
            }

            // Phase 2a: covers saved on disk.
            Self::load_saved_thumbs(&this, cx).await;

            // Phase 2b: scan remaining uncached covers in parallel, grouped by
            // `(folder, album)`. If the first track of an album lacks art, fall
            // back to subsequent tracks in that album before marking it art-less.
            let cover_groups = this
                .read_with(cx, |this, _| {
                    let mut groups: HashMap<(PathBuf, String), Vec<PathBuf>> = HashMap::new();
                    // Songs without an album are each on their own.
                    let mut singles = Vec::new();
                    for track in &this.library_tracks {
                        let offline = || unreachable.iter().any(|d| track.path.starts_with(d));
                        if track.thumb.is_some() || track.no_art || offline() {
                            continue;
                        }
                        match (track.path.parent(), track.album.as_ref()) {
                            (Some(dir), Some(album)) if !track.own_art => {
                                groups
                                    .entry((dir.to_path_buf(), album.to_lowercase()))
                                    .or_default()
                                    .push(track.path.clone());
                            }
                            _ => singles.push(vec![track.path.clone()]),
                        }
                    }
                    groups.into_values().chain(singles).collect::<Vec<_>>()
                })
                .unwrap_or_default();

            // Cap concurrent full-image decodes to 3 threads so multi-megapixel
            // embedded covers don't spike RAM by hundreds of MB on 12+ core CPUs.
            let img_workers = workers.min(3);
            for batch in cover_groups.chunks(img_workers * 6) {
                let scanned = in_parallel(cx, batch, img_workers, |members: Vec<PathBuf>| {
                    let found = members
                        .iter()
                        .find_map(|p| metadata::read_thumb_with_key(p));
                    (members, found)
                })
                .await;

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
                        this.invalidate_thumb_views();
                        cx.notify();
                    }
                    true
                });
                if !matches!(ok, Ok(true)) {
                    return;
                }
            }

            this.update(cx, |this, _| this.save_found_now()).ok();

            // Phase 2c: prune orphaned thumbnail files on disk.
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

    /// Load covers saved by earlier scans (`thumbs-320/<hash>.jpg`), without
    /// opening any audio files or resizing cover images.
    async fn load_saved_thumbs(this: &WeakEntity<Self>, cx: &mut AsyncApp) {
        let groups: Vec<(u64, Vec<PathBuf>)> = this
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

        let workers = worker_count();
        for batch in groups.chunks(workers * 24) {
            let loaded = in_parallel(cx, batch, workers, |(key, paths): (u64, Vec<PathBuf>)| {
                Some((key, paths, metadata::load_disk_thumb(key)?))
            })
            .await;

            let updated = this.update(cx, |this, cx| {
                let mut any_thumb = false;
                for (key, paths, thumb) in loaded.into_iter().flatten() {
                    for path in paths {
                        // The song may have turned out to have a new cover.
                        let track = this.library_by_path.get(&path);
                        let track = track.map(|&ix| &this.library_tracks[ix]);
                        if track.is_some_and(|t| t.thumb_key == Some(key)) {
                            this.apply_thumb_for_path(&path, key, thumb.clone(), false);
                            any_thumb = true;
                        }
                    }
                }
                if any_thumb {
                    this.invalidate_thumb_views();
                    cx.notify();
                }
            });
            if updated.is_err() {
                return;
            }
        }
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
            self.save_found_later();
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
            self.save_found_later();
        }
    }

    /// Show the tags of a song that's new or was changed outside the player.
    /// Its cover may be another one too, so that's looked up again.
    fn apply_changed_tags(&mut self, path: &Path, tags: metadata::BasicTags) {
        for (ix, qt) in self.tracks.iter_mut().enumerate() {
            if qt.path == path {
                qt.title = file_title(path).into();
                qt.thumb = None;
                qt.apply_tags(&tags);
                if self.current == Some(ix) && self.duration.is_none() && qt.duration.is_some() {
                    self.duration = qt.duration;
                }
            }
        }
        if let Some(&lib_ix) = self.library_by_path.get(path) {
            let mut track = LibraryTrack::new(path.to_path_buf());
            track.own_art = self.library_tracks[lib_ix].own_art;
            track.plays = self.library_tracks[lib_ix].plays;
            track.apply_tags(tags);
            self.library_tracks[lib_ix] = track;
        }
    }

    pub(crate) fn mark_library_dirty(&mut self) {
        self.library_dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_changes_and_keeps_songs_on_a_missing_drive() {
        let root = std::env::temp_dir().join(format!("viv-scan-{}", std::process::id()));
        let here = root.join("here");
        let away = root.join("away");
        std::fs::create_dir_all(&here).unwrap();
        let [same, edited, new] = ["a.mp3", "b.mp3", "c.mp3"].map(|name| here.join(name));
        for path in [&same, &edited, &new] {
            std::fs::write(path, "x").unwrap();
        }
        let gone = here.join("d.mp3");
        let offline: Vec<PathBuf> = (10..40).map(|n| away.join(format!("{n}.mp3"))).collect();
        let stamp = library::file_stamp(&same).unwrap();
        let mut saved = HashMap::from([
            (same.clone(), stamp),
            (edited.clone(), (1, 1)),
            (gone, stamp),
        ]);
        saved.extend(offline.iter().map(|path| (path.clone(), stamp)));
        let found = find_songs(&[here, away.clone()], std::slice::from_ref(&same), &saved);
        std::fs::remove_dir_all(&root).unwrap();
        let here = [same, edited.clone(), new.clone()];
        assert_eq!(found.paths, [&here[..], &offline].concat());
        assert_eq!(found.changed, [edited, new]);
        assert_eq!(found.unreachable, [away]);
    }
}
