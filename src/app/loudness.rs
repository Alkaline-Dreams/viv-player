//! Playing every song at the same loudness. Each song is measured once, in
//! the background, and the result is kept in the library file.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::Context;

use crate::{
    app::MusicPlayer,
    audio::loudness::{self, Loudness},
    library,
};

/// How many songs ahead in the queue are measured before the rest of the
/// library.
const LOOK_AHEAD: usize = 4;
/// Measured songs between saves, so the library isn't rewritten for each one.
const SAVE_EVERY: usize = 10;

impl MusicPlayer {
    /// The loudness correction to play `path` at.
    pub(crate) fn gain_for(&self, path: &Path) -> f32 {
        if !self.settings.normalize {
            return 1.;
        }
        let level = self.settings.normalize_level;
        self.library_store
            .loudness
            .get(path)
            .map_or_else(|| level.unmeasured_gain(), |song| song.gain(level))
    }

    /// Apply the current song's correction, after it or the setting changed.
    pub(crate) fn sync_gain(&self) {
        if let Some(engine) = &self.engine
            && let Some(track) = self.current.and_then(|ix| self.tracks.get(ix))
        {
            engine.set_gain(self.gain_for(&track.path));
        }
    }

    /// Whether `path` still has to be measured. Songs already tried since the
    /// app opened are skipped, so a broken file can't be retried forever.
    fn needs_measuring(&self, path: &Path) -> bool {
        if self.loudness_stale.contains(path) {
            return true;
        }
        if self.loudness_tried.contains(path) {
            return false;
        }
        match (
            self.library_store.loudness.get(path),
            self.library_store.tag_cache.get(path),
        ) {
            (None, _) => true,
            (Some(known), Some(file)) => !file.matches_stamp(known.stamp),
            (Some(_), None) => false,
        }
    }

    /// How many library songs are measured, for the settings page.
    pub(crate) fn measured_songs(&self) -> usize {
        self.library_tracks
            .iter()
            .filter(|t| !self.needs_measuring(&t.path))
            .count()
    }

    /// Measure the whole library again. Songs keep their old correction until
    /// the new one is in.
    pub(crate) fn resync_loudness(&mut self, cx: &mut Context<Self>) {
        self.loudness_tried.clear();
        self.loudness_stale = self.library_tracks.iter().map(|t| t.path.clone()).collect();
        self.measure_loudness(cx);
        cx.notify();
    }

    /// Leave the songs that weren't measured again as they were.
    pub(crate) fn cancel_loudness_resync(&mut self, cx: &mut Context<Self>) {
        self.loudness_stale.clear();
        cx.notify();
    }

    /// The song playing now or about to, if it isn't measured yet.
    fn next_to_measure(&self) -> Option<PathBuf> {
        self.tracks
            .iter()
            .skip(self.current.unwrap_or(0))
            .take(1 + LOOK_AHEAD)
            .map(|t| &t.path)
            .find(|p| self.needs_measuring(p))
            .cloned()
    }

    fn next_in_backlog(&mut self) -> Option<PathBuf> {
        while let Some(path) = self.loudness_backlog.pop() {
            if self.needs_measuring(&path) {
                return Some(path);
            }
        }
        None
    }

    /// Measure whatever hasn't been, one song at a time: first what's about
    /// to play, then the rest of the library. If that's already going on, it
    /// takes in what's new. Does nothing while loudness is left alone.
    pub(crate) fn measure_loudness(&mut self, cx: &mut Context<Self>) {
        if !self.settings.normalize {
            return;
        }
        self.loudness_backlog = self
            .library_tracks
            .iter()
            .rev()
            .map(|t| &t.path)
            .filter(|p| self.needs_measuring(p))
            .cloned()
            .collect();
        if self.measuring_loudness
            || (self.loudness_backlog.is_empty() && self.next_to_measure().is_none())
        {
            return;
        }
        self.measuring_loudness = true;

        cx.spawn(async move |this, cx| {
            let mut unsaved = 0;
            loop {
                // The tag editor may be about to replace a file; stay out of its way.
                while this
                    .read_with(cx, |this, _| this.tag_editor.is_some())
                    .unwrap_or(false)
                {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                }
                let next = this.update(cx, |this, cx| {
                    let next = this
                        .settings
                        .normalize
                        .then(|| this.next_to_measure().or_else(|| this.next_in_backlog()));
                    let next = next.flatten();
                    match &next {
                        Some(path) => {
                            this.loudness_stale.remove(path);
                            this.loudness_tried.insert(path.clone());
                        }
                        None => {
                            this.measuring_loudness = false;
                            this.loudness_stale.clear();
                            cx.notify();
                            if unsaved > 0 {
                                this.mark_library_dirty();
                            }
                        }
                    }
                    next.map(|path| (this.library_store.loudness.get(&path).copied(), path))
                });
                let Ok(Some((known, path))) = next else {
                    break;
                };

                let measured = cx
                    .background_executor()
                    .spawn({
                        let path = path.clone();
                        async move {
                            let stamp = library::file_stamp(&path)?;
                            // A file that can't be measured is remembered too,
                            // unless it could be before.
                            Some(loudness::measure(&path, stamp).unwrap_or_else(|_| {
                                known.filter(|k| k.stamp == stamp).unwrap_or(Loudness {
                                    stamp,
                                    ..Loudness::default()
                                })
                            }))
                        }
                    })
                    .await;
                let Some(measured) = measured else { continue };
                unsaved += 1;
                let save = unsaved >= SAVE_EVERY;
                if save {
                    unsaved = 0;
                }
                this.update(cx, |this, cx| {
                    let playing = this
                        .current
                        .and_then(|ix| this.tracks.get(ix))
                        .is_some_and(|t| t.path == path);
                    this.library_store.loudness.insert(path, measured);
                    if playing {
                        this.sync_gain();
                    }
                    if save {
                        this.mark_library_dirty();
                    }
                    if this.show_settings {
                        cx.notify();
                    }
                })
                .ok();
            }
        })
        .detach();
    }
}
