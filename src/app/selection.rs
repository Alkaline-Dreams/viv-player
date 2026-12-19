//! Selecting several songs: Ctrl-click, Shift-click and Ctrl+A.

use std::{collections::HashSet, path::PathBuf};

use gpui::{ClickEvent, Context};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView},
    },
    library,
    ui::widgets::DraggedTrack,
};

/// What a selected row is remembered by, so sorting, or the queue moving on,
/// doesn't shift the selection to other songs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum RowKey {
    /// A song in Songs, Favorites, or on an album's or artist's page.
    Song(PathBuf),
    /// A place in the open playlist, which can hold the same song twice.
    PlaylistRow(usize),
    /// The id of a queue entry.
    Queued(u64),
}

#[derive(Default)]
pub(crate) struct Selection {
    /// The view the rows belong to.
    view: Option<NavView>,
    rows: HashSet<RowKey>,
    /// Where a Shift-click selects from: the last row clicked.
    anchor: Option<RowKey>,
}

impl Selection {
    pub(crate) fn contains(&self, key: &RowKey) -> bool {
        self.rows.contains(key)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub(crate) fn clear(&mut self) {
        self.rows.clear();
        self.anchor = None;
    }

    /// Select nothing, but let the next Shift-click start from `key`.
    pub(crate) fn start_from(&mut self, key: &RowKey) {
        self.rows.clear();
        self.anchor = Some(key.clone());
    }

    fn toggle(&mut self, key: &RowKey) {
        if !self.rows.remove(key) {
            self.rows.insert(key.clone());
        }
        self.anchor = Some(key.clone());
    }

    /// Select everything between the anchor and `key`, in the order shown.
    fn extend_to(&mut self, key: &RowKey, order: &[RowKey], keep_rest: bool) {
        let Some(to) = order.iter().position(|k| k == key) else {
            return;
        };
        let from = self
            .anchor
            .as_ref()
            .and_then(|a| order.iter().position(|k| k == a))
            .unwrap_or_else(|| {
                self.anchor = Some(key.clone());
                to
            });
        if !keep_rest {
            self.rows.clear();
        }
        self.rows
            .extend(order[from.min(to)..=from.max(to)].iter().cloned());
    }

    /// Follow playlist rows to their new places. `None` means a row is gone.
    pub(crate) fn renumber(&mut self, new_place: impl Fn(usize) -> Option<usize>) {
        let follow = |key: RowKey| match key {
            RowKey::PlaylistRow(ix) => new_place(ix).map(RowKey::PlaylistRow),
            other => Some(other),
        };
        self.rows = self.rows.drain().filter_map(follow).collect();
        self.anchor = self.anchor.take().and_then(follow);
    }
}

impl MusicPlayer {
    /// A selection belongs to one view; showing another drops it.
    pub(crate) fn sync_selection(&mut self) {
        if self.selection.view.as_ref() != Some(&self.nav) {
            self.selection.clear();
            self.selection.view = Some(self.nav.clone());
        }
    }

    /// Handle the selecting part of a click on a row. True if that was all
    /// the click was for, so nothing should play or open.
    pub(crate) fn click_selects(
        &mut self,
        key: &RowKey,
        ev: &ClickEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let held = ev.modifiers();
        if held.shift {
            let order: Vec<RowKey> = self.visible_rows().into_iter().map(|(k, _)| k).collect();
            self.selection.extend_to(key, &order, held.secondary(cx));
        } else if held.secondary(cx) {
            self.selection.toggle(key);
        } else {
            self.selection.start_from(key);
            cx.notify();
            return false;
        }
        cx.notify();
        true
    }

    pub(crate) fn select_all(&mut self, cx: &mut Context<Self>) {
        self.selection.rows = self.visible_rows().into_iter().map(|(k, _)| k).collect();
        cx.notify();
    }

    /// The rows of the open track list from top to bottom, as filtered by
    /// the search box.
    fn visible_rows(&self) -> Vec<(RowKey, PathBuf)> {
        let songs = |indices: &[usize]| {
            indices
                .iter()
                .filter_map(|&ix| self.library_tracks.get(ix))
                .map(|t| (RowKey::Song(t.path.clone()), t.path.clone()))
                .collect::<Vec<_>>()
        };
        let matching = |indices: &[usize]| {
            let shown: Vec<usize> = indices
                .iter()
                .copied()
                .filter(|&ix| {
                    self.library_tracks
                        .get(ix)
                        .is_some_and(|t| library::matches_query(t, &self.search_query))
                })
                .collect();
            songs(&shown)
        };
        match &self.nav {
            NavView::Songs | NavView::Favorites => songs(self.cached_visible_song_indices()),
            NavView::AlbumDetail(key) => self
                .view_cache
                .all_albums
                .iter()
                .find(|a| a.key == *key)
                .map(|a| matching(&a.track_indices))
                .unwrap_or_default(),
            NavView::ArtistDetail(key) => self
                .view_cache
                .all_artists
                .iter()
                .find(|a| a.key == *key)
                .map(|a| matching(&a.track_indices))
                .unwrap_or_default(),
            NavView::GenreDetail(key) => self
                .view_cache
                .all_genres
                .iter()
                .find(|g| g.key == *key)
                .map(|g| matching(&g.track_indices))
                .unwrap_or_default(),
            NavView::YearDetail(year) => self
                .view_cache
                .all_years
                .iter()
                .find(|y| y.year == *year)
                .map(|y| matching(&y.track_indices))
                .unwrap_or_default(),
            NavView::Playlist(pl_ix) => self
                .view_cache
                .playlist
                .as_ref()
                .filter(|c| c.pl_ix == *pl_ix)
                .map(|c| {
                    c.rows
                        .iter()
                        .map(|r| (RowKey::PlaylistRow(r.orig_ix), r.fallback_path.clone()))
                        .collect()
                })
                .unwrap_or_default(),
            NavView::Queue => self
                .visible_queue_indices()
                .into_iter()
                .map(|ix| {
                    let t = &self.tracks[ix];
                    (RowKey::Queued(t.id), t.path.clone())
                })
                .collect(),
            NavView::Albums
            | NavView::Artists
            | NavView::Genres
            | NavView::Years
            | NavView::Lyrics => Vec::new(),
        }
    }

    /// How many selected rows are still in the list. Cheap enough for every
    /// frame, unlike [`Self::selected_rows`]. Searching clears the selection, so
    /// none are hidden by that.
    pub(crate) fn selected_count(&self) -> usize {
        if self.selection.is_empty() {
            return 0;
        }
        let selected = |key: RowKey| self.selection.contains(&key);
        match &self.nav {
            NavView::Albums
            | NavView::Artists
            | NavView::Genres
            | NavView::Years
            | NavView::Lyrics => 0,
            // Songs leave the queue when they end.
            NavView::Queue => {
                let queued = self.tracks.iter();
                queued.filter(|t| selected(RowKey::Queued(t.id))).count()
            }
            _ => {
                let favorites = self.nav == NavView::Favorites;
                let listed = |key: &&RowKey| match key {
                    RowKey::Song(path) if favorites => self.library_store.favorites.contains(path),
                    RowKey::Song(path) => self.library_by_path.contains_key(path),
                    RowKey::PlaylistRow(_) => true,
                    RowKey::Queued(_) => false,
                };
                self.selection.rows.iter().filter(listed).count()
            }
        }
    }

    /// The selected rows from top to bottom.
    pub(crate) fn selected_rows(&self) -> Vec<(RowKey, PathBuf)> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        let mut rows = self.visible_rows();
        rows.retain(|(key, _)| self.selection.contains(key));
        rows
    }

    pub(crate) fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected_rows().into_iter().map(|(_, p)| p).collect()
    }

    /// Opening a menu on one of several selected songs acts on all of them.
    /// Opening it on any other song drops the selection.
    pub(crate) fn menu_target(&mut self, target: ContextTarget) -> ContextTarget {
        let key = match &target {
            ContextTarget::Queue(id) => Some(RowKey::Queued(*id)),
            ContextTarget::Library {
                playlist_row: Some((_, row)),
                ..
            } => Some(RowKey::PlaylistRow(*row)),
            ContextTarget::Library { path, .. } => Some(RowKey::Song(path.clone())),
            ContextTarget::Selected | ContextTarget::SidebarPlaylist(_) => None,
        };
        if let Some(key) = key {
            if !self.selection.contains(&key) {
                self.selection.start_from(&key);
            } else if self.selected_count() > 1 {
                return ContextTarget::Selected;
            }
        }
        target
    }

    /// The songs being dragged: the whole selection if the drag began on it.
    pub(crate) fn dragged_paths(&self, dragged: &DraggedTrack) -> Vec<PathBuf> {
        if dragged.count > 1 {
            self.selected_paths()
        } else {
            vec![dragged.path.clone()]
        }
    }

    /// Where the dragged songs are in the open playlist or the queue.
    pub(crate) fn dragged_rows(&self, dragged: &DraggedTrack) -> Vec<usize> {
        let rows = if dragged.count > 1 {
            self.selected_rows()
                .into_iter()
                .map(|(key, _)| key)
                .collect()
        } else {
            vec![dragged.row.clone()]
        };
        rows.into_iter()
            .filter_map(|key| match key {
                RowKey::PlaylistRow(ix) => Some(ix),
                RowKey::Queued(id) => self.tracks.iter().position(|t| t.id == id),
                RowKey::Song(_) => None,
            })
            .collect()
    }

    pub(crate) fn play_selection_next(&mut self, cx: &mut Context<Self>) {
        let rows = self.selected_rows();
        if self.nav != NavView::Queue && self.current.is_none() {
            self.enqueue_paths(rows.into_iter().map(|(_, p)| p).collect(), cx);
            return;
        }
        // Each goes right after the playing song, so start with the last.
        for (key, path) in rows.into_iter().rev() {
            if let RowKey::Queued(id) = key {
                if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                    self.play_next(ix, cx);
                }
            } else {
                self.queue_path_next(path, cx);
            }
        }
    }

    /// Take the selected songs out of the open playlist or the queue.
    pub(crate) fn remove_selection(&mut self, cx: &mut Context<Self>) {
        // From the bottom up, so the places of the rest stay right.
        for (key, _) in self.selected_rows().into_iter().rev() {
            match (key, &self.nav) {
                (RowKey::PlaylistRow(row), &NavView::Playlist(pl_ix)) => {
                    self.remove_from_user_playlist(pl_ix, row, cx);
                }
                (RowKey::Queued(id), _) => {
                    if let Some(ix) = self.tracks.iter().position(|t| t.id == id) {
                        self.remove_track(ix, cx);
                    }
                }
                _ => {}
            }
        }
        self.selection.clear();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(ids: &[usize]) -> HashSet<RowKey> {
        ids.iter().map(|&i| RowKey::PlaylistRow(i)).collect()
    }

    fn order() -> Vec<RowKey> {
        (0..10).map(RowKey::PlaylistRow).collect()
    }

    #[test]
    fn ctrl_click_adds_and_removes_one_song() {
        let mut s = Selection::default();
        s.toggle(&RowKey::PlaylistRow(2));
        s.toggle(&RowKey::PlaylistRow(5));
        assert_eq!(s.rows, rows(&[2, 5]));
        s.toggle(&RowKey::PlaylistRow(2));
        assert_eq!(s.rows, rows(&[5]));
    }

    #[test]
    fn shift_click_selects_from_the_last_click_either_way() {
        let mut s = Selection::default();
        s.start_from(&RowKey::PlaylistRow(4));
        assert!(s.is_empty());
        s.extend_to(&RowKey::PlaylistRow(6), &order(), false);
        assert_eq!(s.rows, rows(&[4, 5, 6]));
        // The other end stays put, so the range can be changed.
        s.extend_to(&RowKey::PlaylistRow(3), &order(), false);
        assert_eq!(s.rows, rows(&[3, 4]));
    }

    #[test]
    fn shift_click_without_a_starting_point_selects_one_song() {
        let mut s = Selection::default();
        s.extend_to(&RowKey::PlaylistRow(3), &order(), false);
        assert_eq!(s.rows, rows(&[3]));
        s.extend_to(&RowKey::PlaylistRow(5), &order(), false);
        assert_eq!(s.rows, rows(&[3, 4, 5]));
    }

    #[test]
    fn ctrl_shift_click_adds_a_range() {
        let mut s = Selection::default();
        s.toggle(&RowKey::PlaylistRow(0));
        s.toggle(&RowKey::PlaylistRow(7));
        s.extend_to(&RowKey::PlaylistRow(8), &order(), true);
        assert_eq!(s.rows, rows(&[0, 7, 8]));
    }

    #[test]
    fn selection_follows_rows_when_one_is_removed() {
        let mut s = Selection {
            rows: rows(&[1, 3, 6]),
            ..Default::default()
        };
        s.renumber(|ix| (ix != 3).then(|| if ix > 3 { ix - 1 } else { ix }));
        assert_eq!(s.rows, rows(&[1, 5]));
    }
}
