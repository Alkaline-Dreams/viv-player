//! Adding and removing library folders, and favorites.

use std::path::{Path, PathBuf};

use gpui::Context;
#[cfg(not(target_os = "android"))]
use gpui::PathPromptOptions;

use crate::{
    app::{MusicPlayer, state::QueueSource},
    tags::metadata,
};

impl MusicPlayer {
    #[cfg(not(target_os = "android"))]
    pub(crate) fn prompt_add_library_folder(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add music folder".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(folders))) = receiver.await {
                this.update(cx, |this, cx| {
                    let mut added = false;
                    for folder in folders {
                        if !this.library_store.folders.contains(&folder) {
                            this.library_store.folders.push(folder);
                            added = true;
                        }
                    }
                    if added {
                        this.library_dirty = true;
                        this.rescan_library(cx);
                    }
                })
                .ok();
            }
        })
        .detach();
    }

    pub(crate) fn add_library_folder(&mut self, folder: PathBuf, cx: &mut Context<Self>) {
        if !self.library_store.folders.contains(&folder) {
            self.library_store.folders.push(folder);
            self.library_dirty = true;
            self.rescan_library(cx);
        }
    }

    pub(crate) fn remove_library_folder(&mut self, folder: &Path, cx: &mut Context<Self>) {
        let before = self.library_store.folders.len();
        self.library_store.folders.retain(|f| f != folder);
        if self.library_store.folders.len() != before {
            self.library_dirty = true;
            self.rescan_library(cx);
        }
    }

    pub(crate) fn remove_standalone_from_library(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.library_store.standalone_files.retain(|p| p != path);
        self.library_dirty = true;
        self.rescan_library(cx);
    }

    pub(crate) fn show_in_folder(&mut self, path: &Path, cx: &mut Context<Self>) {
        #[cfg(not(target_os = "android"))]
        cx.reveal_path(path);
        #[cfg(target_os = "android")]
        if !path
            .parent()
            .is_some_and(crate::android::files::show_folder)
        {
            self.notices
                .problem("This phone has no app that can show the folder");
        }
        cx.notify();
    }

    pub(crate) fn manual_rescan_library(&mut self, cx: &mut Context<Self>) {
        metadata::clear_thumb_cache();
        for t in &mut self.library_tracks {
            t.thumb = None;
            t.thumb_key = None;
            t.no_art = false;
        }
        for cached in self.library_store.tag_cache.values_mut() {
            cached.thumb_key = None;
            cached.no_art = false;
        }
        self.invalidate_view_cache();
        self.rescan_library(cx);
    }

    pub(crate) fn toggle_favorite_path(&mut self, path: &Path, cx: &mut Context<Self>) {
        let added = if self.library_store.favorites.remove(path) {
            false
        } else {
            self.library_store.favorites.insert(path.to_path_buf());
            true
        };
        if self.queue_source == QueueSource::Favorites {
            if added {
                if !self.tracks.iter().any(|t| !t.transient && t.path == path) {
                    self.append_live_queue_path(path.to_path_buf(), cx);
                }
            } else {
                self.remove_live_queue_path(path);
            }
        }
        self.library_dirty = true;
        self.invalidate_songs_cache();
        cx.notify();
    }

    pub(crate) fn set_favorites(&mut self, paths: &[PathBuf], on: bool, cx: &mut Context<Self>) {
        for path in paths {
            if self.library_store.favorites.contains(path) != on {
                self.toggle_favorite_path(path, cx);
            }
        }
    }

    pub(crate) fn toggle_favorite_current(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.playing_track_path() {
            self.toggle_favorite_path(&path, cx);
        }
    }

    pub(crate) fn playing_track_path(&self) -> Option<PathBuf> {
        self.current
            .and_then(|c| self.tracks.get(c))
            .map(|t| t.path.clone())
    }
}
