//! Saving settings and the library to disk.

use gpui::Context;

use crate::{app::MusicPlayer, settings::Settings};

/// How many 1-second periodic ticks between position-only `settings.json` saves.
const POSITION_SAVE_INTERVAL_SECS: u8 = 15;

impl MusicPlayer {
    fn settings_snapshot(&self) -> Settings {
        let (playlist, queue_source, last_track, last_position_ms) = if self.cli_session {
            (
                self.settings.playlist.clone(),
                self.settings.queue_source.clone(),
                self.settings.last_track.clone(),
                self.settings.last_position_ms,
            )
        } else if self.settings.restore_playlist {
            let cur_track = self
                .current
                .and_then(|c| self.tracks.get(c))
                .map(|t| t.path.clone());
            let pos_ms = if cur_track.is_some() {
                self.position.as_millis() as u64
            } else {
                0
            };
            (
                self.tracks.iter().map(|t| t.path.clone()).collect(),
                Some(self.queue_source.clone()),
                cur_track,
                pos_ms,
            )
        } else {
            (Vec::new(), None, None, 0)
        };
        Settings {
            volume: if self.engine.is_some() {
                self.volume()
            } else {
                self.settings.volume
            },
            shuffle: self.shuffle,
            repeat: self.repeat,
            playlist,
            queue_source,
            added_by_hand: if self.cli_session {
                self.settings.added_by_hand
            } else {
                let queued = self.tracks.iter().skip(1);
                queued.take_while(|t| t.by_hand).count()
            },
            last_track,
            last_position_ms,
            ..self.settings.clone()
        }
    }

    /// Cheap check for whether any setting other than `last_position_ms` differs
    /// from `saved_settings`, avoiding cloning `tracks` / `queue_source` every second.
    fn non_position_settings_changed(&self) -> bool {
        let saved = &self.saved_settings;
        let cur_vol = if self.engine.is_some() {
            self.volume()
        } else {
            self.settings.volume
        };
        if cur_vol != saved.volume
            || self.shuffle != saved.shuffle
            || self.repeat != saved.repeat
            || self.settings.accent != saved.accent
            || self.settings.custom_accent != saved.custom_accent
            || self.settings.lyrics_size != saved.lyrics_size
            || self.settings.lyrics_offset_ms != saved.lyrics_offset_ms
            || self.settings.karaoke != saved.karaoke
            || self.settings.karaoke_pace != saved.karaoke_pace
            || self.settings.crossfade_secs != saved.crossfade_secs
            || self.settings.normalize != saved.normalize
            || self.settings.show_remaining_time != saved.show_remaining_time
            || self.settings.restore_playlist != saved.restore_playlist
            || self.settings.library_initialized != saved.library_initialized
            || self.settings.sidebar_width != saved.sidebar_width
            || self.settings.window_bounds != saved.window_bounds
            || self.settings.song_sort != saved.song_sort
            || self.settings.song_sort_asc != saved.song_sort_asc
        {
            return true;
        }
        if self.cli_session {
            return false;
        }
        if !self.settings.restore_playlist {
            return !saved.playlist.is_empty()
                || saved.queue_source.is_some()
                || saved.last_track.is_some()
                || saved.added_by_hand != 0;
        }
        let cur_track = self.current.and_then(|c| self.tracks.get(c)).map(|t| &t.path);
        if cur_track != saved.last_track.as_ref() {
            return true;
        }
        let added = self.tracks.iter().skip(1).take_while(|t| t.by_hand).count();
        if added != saved.added_by_hand {
            return true;
        }
        if saved.queue_source.as_ref() != Some(&self.queue_source) {
            return true;
        }
        if self.tracks.len() != saved.playlist.len() {
            return true;
        }
        !self
            .tracks
            .iter()
            .zip(&saved.playlist)
            .all(|(t, p)| &t.path == p)
    }

    /// Synchronous flush called on quit / window close / Drop.
    pub(crate) fn flush_persistence(&mut self) -> bool {
        let mut status_changed = false;
        let now = self.settings_snapshot();
        if now != self.saved_settings {
            if let Err(err) = now.save() {
                self.status = Some(format!("Couldn't save settings: {err}").into());
                status_changed = true;
            }
            self.saved_settings = now;
        }
        if self.library_dirty || self.saving_library {
            if let Err(err) = self.library_store.save() {
                self.status = Some(format!("Couldn't save library: {err}").into());
                status_changed = true;
            } else {
                self.library_dirty = false;
                self.saving_library = false;
            }
        }
        status_changed
    }

    /// Periodic background save: offloads both `settings.json` and `library.json`
    /// serialization & disk I/O to worker threads so playback and UI actions never
    /// stutter on pretty-printing or `FlushFileBuffers`.
    pub(crate) fn save_periodic(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.saving_settings {
            let non_pos_changed = self.non_position_settings_changed();
            self.position_save_countdown = self.position_save_countdown.saturating_sub(1);
            let pos_due = self.position_save_countdown == 0;
            let pos_changed = pos_due && {
                let cur_pos = if !self.cli_session
                    && self.settings.restore_playlist
                    && self.current.and_then(|c| self.tracks.get(c)).is_some()
                {
                    self.position.as_millis() as u64
                } else {
                    0
                };
                cur_pos != self.saved_settings.last_position_ms
            };
            if non_pos_changed || pos_changed {
                self.position_save_countdown = POSITION_SAVE_INTERVAL_SECS;
                let now = self.settings_snapshot();
                if now != self.saved_settings {
                    let to_save = now.clone();
                    self.saved_settings = now;
                    self.saving_settings = true;
                    let task = cx
                        .background_executor()
                        .spawn(async move { to_save.save() });
                    cx.spawn(async move |this, cx| {
                        let res = task.await;
                        this.update(cx, |this, cx| {
                            this.saving_settings = false;
                            if let Err(err) = res {
                                this.status =
                                    Some(format!("Couldn't save settings: {err}").into());
                                cx.notify();
                            }
                        })
                        .ok();
                    })
                    .detach();
                }
            } else if pos_due {
                self.position_save_countdown = POSITION_SAVE_INTERVAL_SECS;
            }
        }

        if self.library_dirty && self.scanning_library == 0 && !self.saving_library {
            let snapshot = self.library_store.clone();
            self.library_dirty = false;
            self.saving_library = true;
            let task = cx
                .background_executor()
                .spawn(async move { snapshot.save() });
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
        false
    }
}
