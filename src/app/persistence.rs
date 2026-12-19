//! Saving settings and the library to disk.

use gpui::Context;

use crate::{app::MusicPlayer, settings::Settings};

/// How many 1-second periodic ticks between position-only `settings.json` saves.
const POSITION_SAVE_INTERVAL_SECS: u8 = 5;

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
        // Naming every field means that a new one can't be forgotten here.
        let Settings {
            volume,
            shuffle,
            repeat,
            restore_playlist,
            playlist,
            queue_source,
            added_by_hand,
            last_track,
            last_position_ms: _,
            normalize,
            crossfade_secs,
            song_sort,
            song_sort_asc,
            show_remaining_time,
            library_initialized,
            karaoke,
            karaoke_pace,
            lyrics_offset_ms,
            lyrics_size,
            accent,
            custom_accent,
            sidebar_width,
            window_bounds,
        } = &self.saved_settings;
        let now = &self.settings;
        let cur_vol = if self.engine.is_some() {
            self.volume()
        } else {
            now.volume
        };
        if cur_vol != *volume
            || self.shuffle != *shuffle
            || self.repeat != *repeat
            || now.restore_playlist != *restore_playlist
            || now.normalize != *normalize
            || now.crossfade_secs != *crossfade_secs
            || now.song_sort != *song_sort
            || now.song_sort_asc != *song_sort_asc
            || now.show_remaining_time != *show_remaining_time
            || now.library_initialized != *library_initialized
            || now.karaoke != *karaoke
            || now.karaoke_pace != *karaoke_pace
            || now.lyrics_offset_ms != *lyrics_offset_ms
            || now.lyrics_size != *lyrics_size
            || now.accent != *accent
            || now.custom_accent != *custom_accent
            || now.sidebar_width != *sidebar_width
            || now.window_bounds != *window_bounds
        {
            return true;
        }
        if self.cli_session {
            return false;
        }
        let added = self.tracks.iter().skip(1).take_while(|t| t.by_hand).count();
        if added != *added_by_hand {
            return true;
        }
        if !now.restore_playlist {
            return !playlist.is_empty() || queue_source.is_some() || last_track.is_some();
        }
        let cur_track = self.current.and_then(|c| self.tracks.get(c));
        cur_track.map(|t| &t.path) != last_track.as_ref()
            || queue_source.as_ref() != Some(&self.queue_source)
            || !self.tracks.iter().map(|t| &t.path).eq(playlist)
    }

    /// Synchronous flush called on quit / window close / Drop.
    pub(crate) fn flush_persistence(&mut self) -> bool {
        let mut status_changed = false;
        let now = self.settings_snapshot();
        // One being saved in the background might not finish before quitting.
        if now != self.saved_settings || self.saving_settings {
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
                    let turn = Settings::next_turn();
                    self.saved_settings = now;
                    self.saving_settings = true;
                    let task = cx
                        .background_executor()
                        .spawn(async move { to_save.save_in_turn(turn) });
                    cx.spawn(async move |this, cx| {
                        let res = task.await;
                        this.update(cx, |this, cx| {
                            this.saving_settings = false;
                            if let Err(err) = res {
                                this.status = Some(format!("Couldn't save settings: {err}").into());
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
