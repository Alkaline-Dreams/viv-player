//! Creating, changing and playing user playlists.

use std::path::PathBuf;

use gpui::{Context, Window};

use crate::{
    app::{
        MusicPlayer,
        queue::shifted_index,
        state::{ActiveInput, QueueSource},
    },
    library::{PlaylistCoverMode, PlaylistGradient, PlaylistIcon, UserPlaylist},
    ui::{color_picker::ColorPickerTarget, views::NavView},
};

impl MusicPlayer {
    pub(crate) fn create_playlist(
        &mut self,
        initial_tracks: Option<Vec<PathBuf>>,
        cx: &mut Context<Self>,
    ) {
        let ix = self.library_store.playlists.len();
        let name = format!("Playlist {}", ix + 1);
        self.library_store.playlists.push(UserPlaylist {
            name,
            icon: PlaylistIcon::ListMusic,
            gradient: PlaylistGradient::Accent,
            cover_mode: PlaylistCoverMode::Icon,
            tracks: initial_tracks.unwrap_or_default(),
        });
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        self.picking_playlist_icon = None;
        self.nav = NavView::Playlist(ix);
        self.last_non_lyrics_view = NavView::Playlist(ix);
        self.begin_playlist_rename(ix);
        cx.notify();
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
            tracks: orig.tracks,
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
            QueueSource::Playlist(cur) if cur == ix => self.queue_source = QueueSource::None,
            QueueSource::Playlist(cur) if cur > ix => {
                self.queue_source = QueueSource::Playlist(cur - 1)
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

    /// Toggle whether `path` is present in playlist `pl_ix` (adds if absent,
    /// removes if already present). Used by the right-click playlist list.
    pub(crate) fn toggle_path_in_playlist(
        &mut self,
        pl_ix: usize,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(existing_ix) = self
            .library_store
            .playlists
            .get(pl_ix)
            .and_then(|pl| pl.tracks.iter().rposition(|p| p == &path))
        else {
            self.add_path_to_playlist(pl_ix, path, cx);
            return;
        };
        self.remove_from_user_playlist(pl_ix, existing_ix, cx);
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
            self.library_dirty = true;
            self.invalidate_playlist_cache();
            if self.queue_source == QueueSource::Playlist(pl_ix) {
                self.remove_live_queue_path(&removed);
            }
            cx.notify();
        }
    }

    pub(crate) fn move_user_playlist_track(
        &mut self,
        pl_ix: usize,
        from: usize,
        gap: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(pl) = self.library_store.playlists.get_mut(pl_ix) else {
            return;
        };
        let len = pl.tracks.len();
        if from >= len || gap > len || gap == from || gap == from + 1 {
            return;
        }
        let to = if gap > from { gap - 1 } else { gap };
        let item = pl.tracks.remove(from);
        pl.tracks.insert(to, item);
        self.library_dirty = true;
        self.invalidate_playlist_cache();
        if self.queue_source == QueueSource::Playlist(pl_ix)
            && self.tracks.len() == len
            && !self.tracks.iter().any(|t| t.transient)
        {
            let q_item = self.tracks.remove(from);
            self.tracks.insert(to, q_item);
            self.current = self.current.map(|c| shifted_index(c, from, to));
        }
        cx.notify();
    }
}
