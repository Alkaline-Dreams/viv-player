//! Saving settings, the queue and the library to disk.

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
        if let Some(err) = errors.into_iter().flatten().next() {
            self.status = Some(err.into());
        }
        if self.library_dirty || self.saving_library {
            match LIBRARY.save(&self.library_store) {
                Ok(()) => self.library_dirty = false,
                Err(err) => self.status = Some(format!("Couldn't save library: {err}").into()),
            }
        }
    }

    /// Called every second: save what changed. Writing happens on worker
    /// threads so playback and UI actions never stutter on it.
    pub(crate) fn save_periodic(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings_snapshot();
        save_in_background(self, |this| &mut this.saved_settings, settings, cx);
        if !self.saved_queue.saving
            && self.queue_changed()
            && let Some(queue) = self.queue_snapshot()
        {
            save_in_background(self, |this| &mut this.saved_queue, queue, cx);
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

        if self.library_dirty && self.scanning_library == 0 && !self.saving_library {
            let snapshot = self.library_store.clone();
            let turn = JsonFile::next_turn();
            self.library_dirty = false;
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
                        this.status = Some(format!("Couldn't save library: {err}").into());
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }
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
                this.status = Some(format!("Couldn't save {name}: {err}").into());
                cx.notify();
            }
        })
        .ok();
    })
    .detach();
}
