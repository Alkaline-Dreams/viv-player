//! Playing every song at the same loudness. Each song is measured once, in
//! the background, and the result is kept in the library file.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui::Context;

use crate::{
    app::MusicPlayer,
    audio::loudness::{self, Loudness, UNMEASURED_GAIN},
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
        self.library_store
            .loudness
            .get(path)
            .map_or(UNMEASURED_GAIN, Loudness::gain)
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

    /// The song playing now or about to, if it isn't measured yet.
    fn next_to_measure(&self) -> Option<PathBuf> {
        let queued = self
            .up_next_queue
            .iter()
            .take(LOOK_AHEAD)
            .filter_map(|id| self.tracks.iter().find(|t| t.id == *id));
        let from = self.current.unwrap_or(0);
        self.tracks
            .get(from)
            .into_iter()
            .chain(queued)
            .chain(self.tracks.iter().skip(from + 1).take(LOOK_AHEAD))
            .map(|t| &t.path)
            .find(|p| self.needs_measuring(p))
            .cloned()
    }

    /// Measure whatever hasn't been, one song at a time: first what's about
    /// to play, then the rest of the library. Does nothing if it's already
    /// running or loudness is left alone.
    pub(crate) fn measure_loudness(&mut self, cx: &mut Context<Self>) {
        if !self.settings.normalize || self.measuring_loudness {
            return;
        }
        let mut backlog: Vec<PathBuf> = self
            .library_tracks
            .iter()
            .rev()
            .map(|t| &t.path)
            .filter(|p| self.needs_measuring(p))
            .cloned()
            .collect();
        if backlog.is_empty() && self.next_to_measure().is_none() {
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
                let next = this.update(cx, |this, _| {
                    let next = this.settings.normalize.then(|| {
                        this.next_to_measure().or_else(|| {
                            std::iter::from_fn(|| backlog.pop()).find(|p| this.needs_measuring(p))
                        })
                    });
                    let next = next.flatten();
                    match &next {
                        Some(path) => {
                            this.loudness_tried.insert(path.clone());
                        }
                        None => {
                            this.measuring_loudness = false;
                            if unsaved > 0 {
                                this.mark_library_dirty();
                            }
                        }
                    }
                    next
                });
                let Ok(Some(path)) = next else { break };

                let measured = cx
                    .background_executor()
                    .spawn({
                        let path = path.clone();
                        async move {
                            let stamp = library::file_stamp(&path)?;
                            // A file that can't be measured is remembered too.
                            Some(loudness::measure(&path, stamp).unwrap_or(Loudness {
                                stamp,
                                ..Loudness::default()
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
