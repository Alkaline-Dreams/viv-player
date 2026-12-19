//! Saving settings and the library to disk.

use gpui::Context;

use crate::{app::MusicPlayer, settings::Settings};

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

    /// Periodic background save: writes small `settings.json` directly and
    /// offloads `library.json` serialization & disk I/O to a worker thread so
    /// toggling favorites or finishing a scan never stutters the UI.
    pub(crate) fn save_periodic(&mut self, cx: &mut Context<Self>) -> bool {
        let mut status_changed = false;
        let now = self.settings_snapshot();
        if now != self.saved_settings {
            if let Err(err) = now.save() {
                self.status = Some(format!("Couldn't save settings: {err}").into());
                status_changed = true;
            }
            self.saved_settings = now;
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
        status_changed
    }
}
