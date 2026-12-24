//! Sorted and filtered lists, kept between frames so drawing stays cheap.

use std::{sync::Arc, time::Duration};

use gpui::Context;

use crate::{
    app::{
        MusicPlayer,
        state::{HistoryList, NavView, PlaylistRowRef, PlaylistViewCache},
    },
    history,
    library::{self, LibraryTrack, PlaylistCoverMode, SongSort},
};

impl MusicPlayer {
    pub(crate) fn invalidate_view_cache(&mut self) {
        self.forget_leaving_page();
        self.view_cache.songs_dirty = true;
        self.view_cache.history_dirty = true;
        self.view_cache.albums_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.playlist_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
    }

    /// Only thumbnails changed: refresh album/artist summaries and playlist
    /// 2×2 collages without re-sorting Songs, Favorites, or Playlist rows.
    pub(crate) fn invalidate_thumb_views(&mut self) {
        self.view_cache.albums_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
    }

    pub(crate) fn invalidate_search_cache(&mut self) {
        self.forget_leaving_page();
        // Songs that drop out of sight shouldn't stay selected.
        self.selection.clear();
        self.view_cache.songs_dirty = true;
        self.view_cache.history_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.playlist_dirty = true;
    }

    pub(crate) fn invalidate_songs_cache(&mut self) {
        self.forget_leaving_page();
        self.view_cache.songs_dirty = true;
        self.view_cache.history_dirty = true;
    }

    pub(crate) fn invalidate_playlist_cache(&mut self) {
        self.forget_leaving_page();
        self.view_cache.playlist_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
        self.prune_custom_covers();
    }

    pub(crate) fn ensure_songs_cache(&mut self) {
        if !self.view_cache.songs_dirty {
            return;
        }
        let sort = self.settings.song_sort;
        let asc = self.settings.song_sort_asc;
        let query = &self.search_query;

        let mut songs: Vec<usize> = self
            .library_tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| library::matches_query(t, query))
            .map(|(i, _)| i)
            .collect();
        library::sort_track_indices(&self.library_tracks, &mut songs, sort, asc);

        let favorites: Vec<usize> = songs
            .iter()
            .copied()
            .filter(|&ix| {
                self.library_store
                    .favorites
                    .contains(&self.library_tracks[ix].path)
            })
            .collect();

        self.view_cache.songs = Arc::from(songs);
        self.view_cache.favorites = Arc::from(favorites);
        self.view_cache.songs_dirty = false;
    }

    fn ensure_history_cache(&mut self, list: HistoryList) {
        let cached = self.view_cache.history.as_ref();
        if !self.view_cache.history_dirty && cached.is_some_and(|(open, _)| *open == list) {
            return;
        }
        let now = history::now_ms();
        let tracks = &self.library_tracks;
        let mut songs: Vec<usize> = (0..tracks.len())
            .filter(|&ix| match list {
                HistoryList::Recent | HistoryList::MostPlayed => tracks[ix].plays.count > 0,
                HistoryList::Forgotten => self.is_forgotten(ix, now),
            })
            .filter(|&ix| library::matches_query(&tracks[ix], &self.search_query))
            .collect();
        let (sort, ascending) = match list {
            HistoryList::Recent => (SongSort::LastPlayed, false),
            HistoryList::MostPlayed => (SongSort::Plays, false),
            HistoryList::Forgotten => (SongSort::LastPlayed, true),
        };
        library::sort_track_indices(tracks, &mut songs, sort, ascending);
        self.view_cache.history = Some((list, Arc::from(songs)));
        self.view_cache.history_dirty = false;
    }

    pub(crate) fn ensure_view_cache(&mut self) {
        if let NavView::History(list) = self.nav {
            self.ensure_history_cache(list);
        }

        if matches!(self.nav, NavView::Songs | NavView::Favorites) {
            self.ensure_songs_cache();
        }

        if matches!(
            self.nav,
            NavView::Albums | NavView::AlbumDetail(_) | NavView::ArtistDetail(_)
        ) {
            if self.view_cache.albums_dirty {
                self.view_cache.all_albums = library::group_albums(&self.library_tracks, "");
                self.view_cache.albums_dirty = false;
                self.view_cache.albums_filter_dirty = true;
                self.view_cache.artist_albums = None;
            }
            if self.view_cache.albums_filter_dirty {
                self.view_cache.filtered_albums = (!self.search_query.trim().is_empty())
                    .then(|| library::group_albums(&self.library_tracks, &self.search_query));
                self.view_cache.albums_filter_dirty = false;
            }
        }

        if matches!(self.nav, NavView::Artists | NavView::ArtistDetail(_)) {
            if self.view_cache.artists_dirty {
                self.view_cache.all_artists = library::group_artists(&self.library_tracks, "");
                self.view_cache.artists_dirty = false;
                self.view_cache.artist_songs = None;
                self.view_cache.artists_filter_dirty = true;
            }
            if self.view_cache.artists_filter_dirty {
                self.view_cache.filtered_artists = (!self.search_query.trim().is_empty())
                    .then(|| library::group_artists(&self.library_tracks, &self.search_query));
                self.view_cache.artists_filter_dirty = false;
            }
        }

        if let NavView::ArtistDetail(key) = &self.nav {
            let needs_rebuild = self
                .view_cache
                .artist_albums
                .as_ref()
                .is_none_or(|(k, _)| k != key);
            if needs_rebuild {
                let mut indices: Vec<usize> = self
                    .view_cache
                    .all_albums
                    .iter()
                    .enumerate()
                    .filter(|(_, alb)| {
                        alb.artist.to_lowercase() == *key
                            || alb.track_indices.iter().any(|&ix| {
                                library::artist_key_for(&self.library_tracks[ix]) == *key
                            })
                    })
                    .map(|(i, _)| i)
                    .collect();
                indices.sort_by(|&a, &b| {
                    let (aa, ab) = (
                        &self.view_cache.all_albums[a],
                        &self.view_cache.all_albums[b],
                    );
                    aa.year.cmp(&ab.year).then_with(|| aa.title.cmp(&ab.title))
                });
                self.view_cache.artist_albums = Some((key.clone(), indices));
            }

            let sorted = self.view_cache.artist_songs.as_ref();
            if sorted.is_none_or(|(k, _)| k != key) {
                let artist = self.view_cache.all_artists.iter().find(|a| a.key == *key);
                let songs: Arc<[usize]> = match (artist, self.settings.artist_sort) {
                    (Some(a), None) => a.track_indices.clone(),
                    (Some(a), Some(sort)) => {
                        let mut sorted = a.track_indices.to_vec();
                        let asc = self.settings.artist_sort_asc;
                        library::sort_track_indices(&self.library_tracks, &mut sorted, sort, asc);
                        Arc::from(sorted)
                    }
                    (None, _) => Arc::from([]),
                };
                self.view_cache.artist_songs = Some((key.clone(), songs));
            }
        }

        if self.view_cache.playlist_grids_dirty {
            self.view_cache.playlist_grid_thumbs = self
                .library_store
                .playlists
                .iter()
                .map(|pl| {
                    if pl.cover_mode == PlaylistCoverMode::Grid {
                        library::collect_playlist_grid_thumbs(
                            &pl.tracks,
                            &self.library_by_path,
                            &self.library_tracks,
                        )
                    } else {
                        Vec::new()
                    }
                })
                .collect();
            self.view_cache.playlist_grids_dirty = false;
        }

        if let NavView::Playlist(pl_ix) = self.nav {
            let needs_rebuild = self.view_cache.playlist_dirty
                || self
                    .view_cache
                    .playlist
                    .as_ref()
                    .is_none_or(|cached| cached.pl_ix != pl_ix);
            if needs_rebuild {
                self.view_cache.playlist =
                    self.library_store.playlists.get(pl_ix).map(|playlist| {
                        let all_paths = playlist.tracks.clone();
                        let total_count = all_paths.len();
                        let query = &self.search_query;
                        let mut rows = Vec::with_capacity(all_paths.len());
                        let mut visible_paths = Vec::with_capacity(all_paths.len());
                        let mut total_duration = Duration::ZERO;

                        for orig_ix in self.playlist_order(playlist) {
                            let path = &all_paths[orig_ix];
                            let lib_ix = self.library_by_path.get(path).copied();
                            let matches = match lib_ix {
                                Some(ix) => library::matches_query(&self.library_tracks[ix], query),
                                None => {
                                    let tmp = LibraryTrack::new(path.clone());
                                    library::matches_query(&tmp, query)
                                }
                            };
                            if !matches {
                                continue;
                            }
                            if let Some(ix) = lib_ix
                                && let Some(d) = self.library_tracks[ix].duration
                            {
                                total_duration += d;
                            }
                            visible_paths.push(path.clone());
                            rows.push(PlaylistRowRef {
                                orig_ix,
                                lib_ix,
                                fallback_path: path.clone(),
                            });
                        }

                        PlaylistViewCache {
                            pl_ix,
                            total_count,
                            total_duration,
                            visible_paths,
                            rows,
                        }
                    });
                self.view_cache.playlist_dirty = false;
            }
        }
    }

    /// The songs that Songs, Favorites or History shows, whichever is open.
    pub(crate) fn cached_visible_song_arc(&self) -> Arc<[usize]> {
        match self.nav {
            NavView::Favorites => self.view_cache.favorites.clone(),
            NavView::History(_) => self.view_cache.history_songs(),
            _ => self.view_cache.songs.clone(),
        }
    }

    pub(crate) fn set_song_sort(&mut self, sort: SongSort, cx: &mut Context<Self>) {
        if self.settings.song_sort == sort {
            self.settings.song_sort_asc = !self.settings.song_sort_asc;
        } else {
            self.settings.song_sort = sort;
            self.settings.song_sort_asc = sort.starts_ascending();
        }
        self.invalidate_songs_cache();
        self.reset_library_scroll();
        cx.notify();
    }

    /// Sort the songs on artists' pages by a column, or the other way round if
    /// they already are. `None` goes back to album by album, oldest first.
    pub(crate) fn set_artist_sort(&mut self, sort: Option<SongSort>, cx: &mut Context<Self>) {
        let s = &mut self.settings;
        s.artist_sort_asc = if sort == s.artist_sort {
            sort.is_none() || !s.artist_sort_asc
        } else {
            sort.is_none_or(SongSort::starts_ascending)
        };
        s.artist_sort = sort;
        self.view_cache.artist_songs = None;
        self.library_smooth
            .handle
            .set_offset(gpui::point(gpui::px(0.), gpui::px(0.)));
        self.library_smooth.sync();
        cx.notify();
    }
}
