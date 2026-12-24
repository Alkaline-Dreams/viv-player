//! Saving settings, the queue and the library to disk. For the history, see
//! [`super::play_log`].

use std::time::{Duration, Instant};

use gpui::Context;
use serde::Serialize;

use crate::{
    app::{
        MusicPlayer,
        session::{SavedPosition, SavedQueue},
    },
    settings::Settings,
    storage::{JsonFile, LIBRARY},
};

/// How long covers and loudness found in the background wait to be saved. The
/// whole library is written each time, and they can be found again.
const SAVE_FOUND_EVERY: Duration = Duration::from_secs(5 * 60);

/// What a file holds, so it's only written when that changes.
pub(crate) struct Saved<T: 'static> {
    file: &'static JsonFile,
    /// What to call it if it can't be saved.
    name: &'static str,
    /// `None` if it has yet to be saved.
    value: Option<T>,
    saving: bool,
}

impl<T> Saved<T> {
    pub(crate) fn new(file: &'static JsonFile, name: &'static str, value: Option<T>) -> Self {
        Self {
            file,
            name,
            value,
            saving: false,
        }
    }
}

impl MusicPlayer {
    fn settings_snapshot(&self) -> Settings {
        Settings {
            volume: if self.engine.is_some() {
                self.volume()
            } else {
                self.settings.volume
            },
            shuffle: self.shuffle,
            repeat: self.repeat,
            ..self.settings.clone()
        }
    }

    /// Songs opened from the command line don't replace the saved queue.
    fn queue_snapshot(&self) -> Option<SavedQueue> {
        if self.cli_session {
            return None;
        }
        Some(if self.settings.restore_playlist {
            SavedQueue {
                songs: self.tracks.iter().map(|t| t.path.clone()).collect(),
                source: Some(self.queue_source.clone()),
                added_by_hand: self.added_by_hand(),
            }
        } else {
            SavedQueue::default()
        })
    }

    fn position_snapshot(&self) -> Option<SavedPosition> {
        if self.cli_session {
            return None;
        }
        let current = self.current_track();
        let current = current.filter(|_| self.settings.restore_playlist);
        Some(
            current.map_or_else(SavedPosition::default, |track| SavedPosition {
                song: Some(track.path.clone()),
                position_ms: self.position.as_millis() as u64,
            }),
        )
    }

    fn added_by_hand(&self) -> usize {
        let queued = self.tracks.iter().skip(1);
        queued.take_while(|t| t.by_hand).count()
    }

    /// Whether the queue differs from the saved one. It can be long, so this
    /// doesn't copy it.
    fn queue_changed(&self) -> bool {
        let Some(saved) = &self.saved_queue.value else {
            return true;
        };
        if !self.settings.restore_playlist {
            return *saved != SavedQueue::default();
        }
        saved.source.as_ref() != Some(&self.queue_source)
            || saved.added_by_hand != self.added_by_hand()
            || !self.tracks.iter().map(|t| &t.path).eq(&saved.songs)
    }

    /// Synchronous flush called on quit / window close / Drop.
    pub(crate) fn flush_persistence(&mut self) {
        let settings = self.settings_snapshot();
        let queue = self.queue_snapshot();
        let position = self.position_snapshot();
        let mut errors = vec![save_now(&mut self.saved_settings, settings)];
        errors.extend(queue.map(|queue| save_now(&mut self.saved_queue, queue)));
        errors.extend(position.map(|position| save_now(&mut self.saved_position, position)));
        errors.push(self.save_plays_now());
        if let Some(err) = errors.into_iter().flatten().next() {
            self.notices.problem(err);
        }
        if self.library_dirty || self.library_found_since.is_some() || self.saving_library {
            match LIBRARY.save(&self.library_store) {
                Ok(()) => {
                    self.library_dirty = false;
                    self.library_found_since = None;
                }
                Err(err) => self
                    .notices
                    .problem(format!("Couldn't save library: {err}")),
            }
        }
    }

    /// Save what background work found, though not right away.
    pub(crate) fn save_found_later(&mut self) {
        self.library_found_since.get_or_insert_with(Instant::now);
    }

    /// The background work is done, so what it found needn't wait any longer.
    pub(crate) fn save_found_now(&mut self) {
        self.library_dirty |= self.library_found_since.is_some();
    }

    /// Called every second: save what changed. Writing happens on worker
    /// threads so playback and UI actions never stutter on it.
    pub(crate) fn save_periodic(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings_snapshot();
        save_in_background(self, |this| &mut this.saved_settings, settings, cx);
        let queue_rev = (self.queue_rev, self.settings.restore_playlist);
        if !self.saved_queue.saving
            && !(self.saved_queue.value.is_some() && self.saved_queue_rev == Some(queue_rev))
        {
            if self.queue_changed() {
                if let Some(queue) = self.queue_snapshot() {
                    self.saved_queue_rev = Some(queue_rev);
                    save_in_background(self, |this| &mut this.saved_queue, queue, cx);
                }
            } else {
                self.saved_queue_rev = Some(queue_rev);
            }
        }
        if let Some(position) = self.position_snapshot() {
            let due = match &self.saved_position.value {
                None => true,
                Some(prev) => {
                    prev.song != position.song
                        || prev.position_ms.abs_diff(position.position_ms) >= 5_000
                }
            };
            if due {
                save_in_background(self, |this| &mut this.saved_position, position, cx);
            }
        }

        let due = library_due(self.library_dirty, self.library_found_since, Instant::now());
        if due && self.scanning_library == 0 && !self.saving_library {
            let snapshot = self.library_store.clone();
            let turn = JsonFile::next_turn();
            self.library_dirty = false;
            self.library_found_since = None;
            self.saving_library = true;
            let task = cx
                .background_executor()
                .spawn(async move { LIBRARY.save_in_turn(&snapshot, turn) });
            cx.spawn(async move |this, cx| {
                let res = task.await;
                this.update(cx, |this, cx| {
                    this.saving_library = false;
                    if let Err(err) = res {
                        this.library_dirty = true;
                        this.notices.repeated_problem(
                            format!("Couldn't save library: {err}"),
                            Instant::now(),
                        );
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }
}

fn library_due(dirty: bool, found_since: Option<Instant>, now: Instant) -> bool {
    dirty || found_since.is_some_and(|since| now.duration_since(since) >= SAVE_FOUND_EVERY)
}

/// Save `now` unless the file has it already. Returns what went wrong.
fn save_now<T: PartialEq + Serialize>(slot: &mut Saved<T>, now: T) -> Option<String> {
    // One being saved in the background might not finish before quitting.
    if slot.value.as_ref() == Some(&now) && !slot.saving {
        return None;
    }
    let result = slot.file.save(&now);
    slot.value = result.is_ok().then_some(now);
    let err = result.err()?;
    Some(format!("Couldn't save {}: {err}", slot.name))
}

fn save_in_background<T: Clone + PartialEq + Serialize + Send + 'static>(
    this: &mut MusicPlayer,
    slot: fn(&mut MusicPlayer) -> &mut Saved<T>,
    now: T,
    cx: &mut Context<MusicPlayer>,
) {
    let saved = slot(this);
    if saved.saving || saved.value.as_ref() == Some(&now) {
        return;
    }
    let (file, name, turn) = (saved.file, saved.name, JsonFile::next_turn());
    saved.value = Some(now.clone());
    saved.saving = true;
    let task = cx
        .background_executor()
        .spawn(async move { file.save_in_turn(&now, turn) });
    cx.spawn(async move |this, cx| {
        let result = task.await;
        this.update(cx, |this, cx| {
            let saved = slot(this);
            saved.saving = false;
            if let Err(err) = result {
                // Try again in a second.
                saved.value = None;
                let problem = format!("Couldn't save {name}: {err}");
                this.notices.repeated_problem(problem, Instant::now());
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_background_work_found_waits_to_be_saved() {
        let start = Instant::now();
        let later = start + SAVE_FOUND_EVERY;
        assert!(!library_due(false, None, later));
        assert!(library_due(true, None, start));
        assert!(!library_due(
            false,
            Some(start),
            start + SAVE_FOUND_EVERY / 2
        ));
        assert!(library_due(false, Some(start), later));
        assert!(library_due(true, Some(start), start));
    }
}
