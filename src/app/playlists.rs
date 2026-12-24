//! Creating, changing and playing user playlists.

use std::path::PathBuf;

use gpui::{Context, Window};

use crate::{
    app::{
        MusicPlayer,
        queue::{moved_order, reorder},
        state::{ActiveInput, NavView, QueueSource},
    },
    library::{
        self, ImageFilter, PlaylistCoverMode, PlaylistGradient, PlaylistIcon, SongSort,
        UserPlaylist,
    },
    ui::color_picker::ColorPickerTarget,
};

impl MusicPlayer {
    pub(crate) fn create_playlist(
        &mut self,
        initial_tracks: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        let name = format!("Playlist {}", self.library_store.playlists.len() + 1);
        let ix = self.add_playlist(name, initial_tracks.unwrap_or_default());
        self.begin_playlist_rename(ix);
        cx.notify();
    }

    /// Add a playlist and open it. Returns which one it is.
    pub(super) fn add_playlist(&mut self, name: String, tracks: Vec<PathBuf>) -> usize {
        let ix = self.library_store.playlists.len();
        self.library_store.playlists.push(UserPlaylist {
            name,
            icon: PlaylistIcon::default(),
            gradient: PlaylistGradient::Accent,
            cover_mode: PlaylistCoverMode::Icon,
            image_crop: None,
            image_filter: ImageFilter::default(),
            tracks,
            sort: None,
            sort_descending: false,
        });
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        self.picking_playlist_icon = None;
        self.nav = NavView::Playlist(ix);
        self.last_non_lyrics_view = NavView::Playlist(ix);
        ix
    }

    pub(crate) fn start_renaming_playlist(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ix < self.library_store.playlists.len() {
            self.begin_playlist_rename(ix);
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    pub(crate) fn duplicate_playlist(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(orig) = self.library_store.playlists.get(ix).cloned() else {
            return;
        };
        let base = if orig.name.trim().is_empty() {
            format!("Playlist {}", ix + 1)
        } else {
            orig.name
        };
        let new_ix = self.library_store.playlists.len();
        self.library_store.playlists.push(UserPlaylist {
            name: format!("{base} (Copy)"),
            icon: orig.icon,
            gradient: orig.gradient,
            cover_mode: orig.cover_mode,
            image_crop: orig.image_crop,
            image_filter: orig.image_filter,
            tracks: orig.tracks,
            sort: orig.sort,
            sort_descending: orig.sort_descending,
        });
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        self.picking_playlist_icon = None;
        self.nav = NavView::Playlist(new_ix);
        self.last_non_lyrics_view = NavView::Playlist(new_ix);
        cx.notify();
    }

    pub(crate) fn delete_playlist(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix >= self.library_store.playlists.len() {
            return;
        }
        self.library_store.playlists.remove(ix);
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        match self.queue_source {
            QueueSource::Playlist(cur) if cur == ix => {
                self.queue_source = QueueSource::default();
                self.queue_rev = self.queue_rev.wrapping_add(1);
            }
            QueueSource::Playlist(cur) if cur > ix => {
                self.queue_source = QueueSource::Playlist(cur - 1);
                self.queue_rev = self.queue_rev.wrapping_add(1);
            }
            _ => {}
        }
        match self.picking_playlist_icon {
            Some(cur) if cur == ix => self.picking_playlist_icon = None,
            Some(cur) if cur > ix => self.picking_playlist_icon = Some(cur - 1),
            _ => {}
        }
        if let Some(cp) = self.color_picker.as_mut() {
            match cp.target {
                ColorPickerTarget::PlaylistGradientStart(cur)
                | ColorPickerTarget::PlaylistGradientEnd(cur)
                    if cur == ix =>
                {
                    self.color_picker = None;
                }
                ColorPickerTarget::PlaylistGradientStart(cur) if cur > ix => {
                    cp.target = ColorPickerTarget::PlaylistGradientStart(cur - 1);
                }
                ColorPickerTarget::PlaylistGradientEnd(cur) if cur > ix => {
                    cp.target = ColorPickerTarget::PlaylistGradientEnd(cur - 1);
                }
                _ => {}
            }
        }
        match self.active_input {
            Some(ActiveInput::PlaylistName(cur)) if cur == ix => self.cancel_playlist_rename(),
            Some(ActiveInput::PlaylistName(cur)) if cur > ix => {
                self.active_input = Some(ActiveInput::PlaylistName(cur - 1));
            }
            _ => {}
        }
        match self.nav {
            NavView::Playlist(cur) if cur == ix => self.nav = NavView::Songs,
            NavView::Playlist(cur) if cur > ix => self.nav = NavView::Playlist(cur - 1),
            _ => {}
        }
        match self.last_non_lyrics_view {
            NavView::Playlist(cur) if cur == ix => self.last_non_lyrics_view = NavView::Songs,
            NavView::Playlist(cur) if cur > ix => {
                self.last_non_lyrics_view = NavView::Playlist(cur - 1);
            }
            _ => {}
        }
        let fix_stack = |stack: &mut Vec<NavView>| {
            stack.retain_mut(|v| match v {
                NavView::Playlist(cur) if *cur == ix => false,
                NavView::Playlist(cur) if *cur > ix => {
                    *cur -= 1;
                    true
                }
                _ => true,
            });
        };
        fix_stack(&mut self.nav_back_stack);
        fix_stack(&mut self.nav_forward_stack);
        cx.notify();
    }

    pub(crate) fn add_path_to_playlist(
        &mut self,
        pl_ix: usize,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix) {
            pl.tracks.push(path.clone());
            self.library_dirty = true;
            self.invalidate_playlist_cache();
            if self.queue_source == QueueSource::Playlist(pl_ix) {
                self.append_live_queue_path(path, cx);
            }
            cx.notify();
        }
    }

    /// Add the songs the playlist doesn't have yet. If it has them all, take
    /// them out instead. Used by the right-click playlist list.
    pub(crate) fn toggle_paths_in_playlist(
        &mut self,
        pl_ix: usize,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let place = |this: &Self, path: &PathBuf| {
            let pl = this.library_store.playlists.get(pl_ix)?;
            pl.tracks.iter().rposition(|p| p == path)
        };
        let has_all = paths.iter().all(|p| place(self, p).is_some());
        for path in paths {
            match place(self, &path) {
                Some(row) if has_all => self.remove_from_user_playlist(pl_ix, row, cx),
                None if !has_all => self.add_path_to_playlist(pl_ix, path, cx),
                _ => {}
            }
        }
    }

    pub(crate) fn remove_from_user_playlist(
        &mut self,
        pl_ix: usize,
        row_ix: usize,
        cx: &mut Context<Self>,
    ) {
        if let Some(pl) = self.library_store.playlists.get_mut(pl_ix)
            && row_ix < pl.tracks.len()
        {
            let removed = pl.tracks.remove(row_ix);
            let left = pl.tracks.iter().filter(|p| **p == removed).count();
            self.library_dirty = true;
            self.invalidate_playlist_cache();
            if self.nav == NavView::Playlist(pl_ix) {
                self.selection
                    .renumber(|ix| (ix != row_ix).then(|| if ix > row_ix { ix - 1 } else { ix }));
            }
            // The one removed may have played already.
            let queued = self
                .tracks
                .iter()
                .filter(|t| !t.transient && t.path == removed)
                .count();
            if self.queue_source == QueueSource::Playlist(pl_ix) && queued > left {
                self.remove_live_queue_path(&removed);
            }
            cx.notify();
        }
    }

    /// The rows of a playlist in the order it's shown and played.
    pub(crate) fn playlist_order(&self, pl: &UserPlaylist) -> Vec<usize> {
        let Some(sort) = pl.sort else {
            return (0..pl.tracks.len()).collect();
        };
        let rows: Vec<Option<usize>> = pl
            .tracks
            .iter()
            .map(|path| self.library_by_path.get(path).copied())
            .collect();
        library::sorted_rows(&self.library_tracks, &rows, sort, !pl.sort_descending)
    }

    /// The songs of a playlist in the order it's shown and played.
    pub(crate) fn playlist_songs(&self, pl_ix: usize) -> Vec<PathBuf> {
        let Some(pl) = self.library_store.playlists.get(pl_ix) else {
            return Vec::new();
        };
        self.playlist_order(pl)
            .into_iter()
            .map(|ix| pl.tracks[ix].clone())
            .collect()
    }

    /// Sort a playlist by a column, or the other way round if it already is.
    /// `None` goes back to the order the user put the songs in.
    pub(crate) fn sort_playlist(
        &mut self,
        pl_ix: usize,
        sort: Option<SongSort>,
        cx: &mut Context<Self>,
    ) {
        let Some(pl) = self.library_store.playlists.get_mut(pl_ix) else {
            return;
        };
        pl.sort_descending = match sort {
            Some(_) if pl.sort == sort => !pl.sort_descending,
            Some(sort) => !sort.starts_ascending(),
            None => false,
        };
        pl.sort = sort;
        self.library_dirty = true;
        self.view_cache.playlist_dirty = true;
        self.reset_library_scroll();
        cx.notify();
    }

    /// Move songs, together, to the gap before row `gap`.
    pub(crate) fn move_user_playlist_tracks(
        &mut self,
        pl_ix: usize,
        picked: &[usize],
        gap: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(pl) = self.library_store.playlists.get_mut(pl_ix) else {
            return;
        };
        let len = pl.tracks.len();
        let order = moved_order(len, picked, gap);
        if order.is_sorted() {
            return;
        }
        let before = pl.tracks.clone();
        reorder(&mut pl.tracks, &order);
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        let new_place = |old: usize| order.iter().position(|&ix| ix == old);
        if self.nav == NavView::Playlist(pl_ix) {
            self.selection.renumber(new_place);
        }
        if self.queue_source == QueueSource::Playlist(pl_ix) {
            self.follow_playlist_order(&before);
        }
        cx.notify();
    }
}
