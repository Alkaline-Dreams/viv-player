//! Sorted and filtered lists, kept between frames so drawing stays cheap.

use std::{sync::Arc, time::Duration};

use gpui::Context;

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, PlaylistRowRef, PlaylistViewCache},
    },
    library::{self, LibraryTrack, PlaylistCoverMode, SongSort},
};

impl MusicPlayer {
    pub(crate) fn invalidate_view_cache(&mut self) {
        self.view_cache.songs_dirty = true;
        self.view_cache.albums_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.genres_dirty = true;
        self.view_cache.genres_filter_dirty = true;
        self.view_cache.years_dirty = true;
        self.view_cache.years_filter_dirty = true;
        self.view_cache.playlist_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
    }

    pub(crate) fn invalidate_search_cache(&mut self) {
        // Songs that drop out of sight shouldn't stay selected.
        self.selection.clear();
        self.view_cache.songs_dirty = true;
        self.view_cache.albums_filter_dirty = true;
        self.view_cache.artists_filter_dirty = true;
        self.view_cache.genres_filter_dirty = true;
        self.view_cache.years_filter_dirty = true;
        self.view_cache.playlist_dirty = true;
    }

    pub(crate) fn invalidate_songs_cache(&mut self) {
        self.view_cache.songs_dirty = true;
    }

    pub(crate) fn invalidate_playlist_cache(&mut self) {
        self.view_cache.playlist_dirty = true;
        self.view_cache.playlist_grids_dirty = true;
        self.prune_playlist_custom_covers();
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

    pub(crate) fn ensure_view_cache(&mut self) {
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
                self.view_cache.artists_filter_dirty = true;
            }
            if self.view_cache.artists_filter_dirty {
                self.view_cache.filtered_artists = (!self.search_query.trim().is_empty())
                    .then(|| library::group_artists(&self.library_tracks, &self.search_query));
                self.view_cache.artists_filter_dirty = false;
            }
        }

        if matches!(self.nav, NavView::Genres | NavView::GenreDetail(_)) {
            if self.view_cache.genres_dirty {
                self.view_cache.all_genres = library::group_genres(&self.library_tracks, "");
                self.view_cache.genres_dirty = false;
                self.view_cache.genres_filter_dirty = true;
            }
            if self.view_cache.genres_filter_dirty {
                self.view_cache.filtered_genres = (!self.search_query.trim().is_empty())
                    .then(|| library::group_genres(&self.library_tracks, &self.search_query));
                self.view_cache.genres_filter_dirty = false;
            }
        }

        if matches!(self.nav, NavView::Years | NavView::YearDetail(_)) {
            if self.view_cache.years_dirty {
                self.view_cache.all_years = library::group_years(&self.library_tracks, "");
                self.view_cache.years_dirty = false;
                self.view_cache.years_filter_dirty = true;
            }
            if self.view_cache.years_filter_dirty {
                self.view_cache.filtered_years = (!self.search_query.trim().is_empty())
                    .then(|| library::group_years(&self.library_tracks, &self.search_query));
                self.view_cache.years_filter_dirty = false;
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

    pub(crate) fn cached_visible_song_indices(&self) -> &[usize] {
        if self.nav == NavView::Favorites {
            &self.view_cache.favorites
        } else {
            &self.view_cache.songs
        }
    }

    pub(crate) fn cached_visible_song_arc(&self) -> Arc<[usize]> {
        if self.nav == NavView::Favorites {
            self.view_cache.favorites.clone()
        } else {
            self.view_cache.songs.clone()
        }
    }

    pub(crate) fn set_song_sort(&mut self, sort: SongSort, cx: &mut Context<Self>) {
        if self.settings.song_sort == sort {
            self.settings.song_sort_asc = !self.settings.song_sort_asc;
        } else {
            self.settings.song_sort = sort;
            self.settings.song_sort_asc = true;
        }
        self.invalidate_songs_cache();
        self.reset_library_scroll();
        cx.notify();
    }
}
