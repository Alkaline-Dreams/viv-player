//! Right-click menus.

use std::{path::PathBuf, sync::Arc};

use gpui::{
    AnyElement, ClipboardItem, Context, Div, ElementId, Hsla, Pixels, Point, SharedString,
    Stateful, anchored, deferred, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView},
    },
    format::format_count,
    library::{self, AlbumKey},
    settings::palette,
    theme::{BUTTON, CORNER, MUTED, PANEL, TRACK_BG, scaled},
    ui::{
        crop_editor::PictureOf,
        icons::{Icon, icon},
        menu_sheet::MenuSheet,
        playlist_cover::{favorites_cover, render_playlist_cover_box},
        widgets::menu_row_el,
    },
};

impl MusicPlayer {
    /// Floating right-click menu for a Library track, Queue entry, the playing song, an
    /// album or a Sidebar playlist.
    pub(crate) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (target, position) = match (&self.context_menu, &self.menu_sheet) {
            (Some(menu), _) => (menu.target.clone(), menu.position),
            // It's still on its way down.
            (None, Some(closing)) => (closing.target().clone(), Point::default()),
            (None, None) => return None,
        };
        let sheet = self.menu_sheet.is_some();

        if let ContextTarget::SidebarPlaylist(pl_ix) = target {
            if !sheet {
                self.library_store.playlists.get(pl_ix)?;
            }
            let paths_play = self.playlist_songs(pl_ix);
            let has_songs = !paths_play.is_empty();
            let paths_shuffle = paths_play.clone();
            let paths_queue = paths_play.clone();
            let body =
                menu_box(sheet)
                    .when(has_songs, |d| {
                        d.child(menu_row(sheet, "pl-menu-play", "Play", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.play_playlist(pl_ix, &paths_play, 0, false, cx);
                            }),
                        ))
                        .child(
                            menu_row(sheet, "pl-menu-shuffle", "Shuffle", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.play_playlist(pl_ix, &paths_shuffle, 0, true, cx);
                                }),
                            ),
                        )
                        .child(
                            menu_row(sheet, "pl-menu-queue", "Add to queue", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.enqueue_paths(paths_queue.clone(), cx);
                                }),
                            ),
                        )
                        .child(separator())
                    })
                    .child(menu_row(sheet, "pl-menu-add", "Add songs", false).on_click(
                        cx.listener(move |this, _, _, cx| this.open_song_picker(pl_ix, cx)),
                    ))
                    .child(
                        menu_row(sheet, "pl-menu-icon", "Change cover", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.navigate(NavView::Playlist(pl_ix), cx);
                                this.picking_playlist_icon = Some(pl_ix);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(menu_row(sheet, "pl-menu-rename", "Rename", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.start_renaming_playlist(pl_ix, window, cx);
                        }),
                    ))
                    .child(menu_row(sheet, "pl-menu-dup", "Duplicate", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.duplicate_playlist(pl_ix, cx);
                        }),
                    ))
                    .when(has_songs, |d| {
                        d.child(menu_row(sheet, "pl-menu-export", "Export", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.export_playlist(pl_ix, cx);
                                cx.notify();
                            }),
                        ))
                    })
                    .child(separator())
                    .child(menu_row(sheet, "pl-menu-delete", "Delete", true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.delete_playlist(pl_ix, cx);
                        }),
                    ));
            return Some(self.float_menu(body, position, cx));
        }

        if target == ContextTarget::Selected {
            let body = self.render_selection_menu(cx)?;
            return Some(self.float_menu(body, position, cx));
        }

        if let ContextTarget::Album(key) = &target {
            let body = self.render_album_menu(key, cx);
            return Some(self.float_menu(body, position, cx));
        }

        if let ContextTarget::Artist(key) = &target {
            let body = self.render_artist_menu(key, cx);
            return Some(self.float_menu(body, position, cx));
        }

        if let ContextTarget::AddToPlaylist {
            path,
            open_playlist,
        } = &target
        {
            let paths = std::slice::from_ref(path);
            let favorites = self.favorites_row(path, cx);
            let body =
                self.add_playlist_rows(menu_box(sheet), paths, *open_playlist, Some(favorites), cx);
            return Some(self.float_menu(body, position, cx));
        }

        let (path, queue_ix, playlist_row) = match &target {
            ContextTarget::Queue(id) => {
                match self.tracks.iter().position(|t| t.id == *id) {
                    Some(ix) => (self.tracks[ix].path.clone(), Some(ix), None),
                    // It was just removed.
                    None => {
                        let song = self.menu_sheet.as_ref().and_then(MenuSheet::song)?;
                        (song.clone(), Some(usize::MAX), None)
                    }
                }
            }
            ContextTarget::Library { path, playlist_row } => (path.clone(), None, *playlist_row),
            ContextTarget::Playing(path) => (path.clone(), None, None),
            ContextTarget::Selected
            | ContextTarget::AddToPlaylist { .. }
            | ContextTarget::Album(_)
            | ContextTarget::Artist(_)
            | ContextTarget::SidebarPlaylist(_) => unreachable!(),
        };
        let lib = self
            .library_by_path
            .get(&path)
            .map(|&i| &self.library_tracks[i]);
        let album_key = lib
            .filter(|l| l.album.is_some())
            .map(library::album_key_for);
        let artist_key = lib
            .filter(|l| l.artist.is_some())
            .map(library::artist_key_for);

        let is_playing_this = match queue_ix {
            Some(ix) => self.current == Some(ix) && self.active,
            None => self.playing_track_path().as_deref() == Some(path.as_path()) && self.active,
        };
        let paused = self
            .engine
            .as_ref()
            .is_some_and(super::super::audio::engine::AudioEngine::is_paused);
        let play_label = match (is_playing_this, paused) {
            (true, false) => "Pause",
            (true, true) => "Resume",
            _ => "Play",
        };
        let is_fav = self.library_store.favorites.contains(&path);

        let play_path = path.clone();
        let next_path = path.clone();
        let enqueue_path = path.clone();
        let fav_path = path.clone();
        let info_path = path.clone();
        let edit_path = path.clone();
        let reveal_path = path.clone();
        let copy_path = path.clone();

        let mut body = menu_box(sheet)
            .child(
                menu_row(sheet, "menu-play", play_label, false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        if is_playing_this {
                            this.toggle_play(cx);
                        } else if let Some(ix) = queue_ix {
                            this.play_index(ix, cx);
                        } else {
                            this.play_single_path(play_path.clone(), cx);
                        }
                    },
                )),
            )
            .child(
                menu_row(sheet, "menu-play-next", "Play next", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        if let Some(ix) = queue_ix {
                            this.play_next(ix, cx);
                        } else {
                            this.queue_path_next(next_path.clone(), cx);
                        }
                    },
                )),
            )
            .when(queue_ix.is_none(), |d| {
                d.child(
                    menu_row(sheet, "menu-enqueue", "Add to queue", false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.context_menu = None;
                            this.enqueue_paths(vec![enqueue_path.clone()], cx);
                        },
                    )),
                )
            })
            .child(
                menu_row(
                    sheet,
                    "menu-fav",
                    if is_fav {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.toggle_favorite_path(&fav_path, cx);
                })),
            );

        if album_key.is_some() || artist_key.is_some() {
            body = body
                .child(separator())
                .when_some(album_key, |d, ak| {
                    d.child(
                        menu_row(sheet, "menu-go-album", "Go to album", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                            }),
                        ),
                    )
                })
                .when_some(artist_key, |d, ark| {
                    d.child(
                        menu_row(sheet, "menu-go-artist", "Go to artist", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.navigate(NavView::ArtistDetail(ark.clone()), cx);
                            }),
                        ),
                    )
                });
        }

        let add_playlists = |body: Stateful<Div>, cx: &mut Context<Self>| {
            self.add_playlist_rows(
                body.child(separator()),
                std::slice::from_ref(&path),
                playlist_row.map(|(pl_ix, _)| pl_ix),
                None,
                cx,
            )
        };
        if !sheet {
            body = add_playlists(body, cx);
        }

        body = body
            .child(separator())
            .child(
                menu_row(sheet, "menu-edit", "Edit tags and cover", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.open_tag_editor(edit_path.clone(), cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "menu-info", "Song info", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.open_track_info(info_path.clone(), cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "menu-reveal", "Show in folder", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.show_in_folder(&reveal_path, cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "menu-copy", "Copy path", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            copy_path.display().to_string(),
                        ));
                        cx.notify();
                    },
                )),
            );

        if let Some(ix) = queue_ix {
            body = body.child(separator()).child(
                menu_row(sheet, "menu-remove-q", "Remove from queue", true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_track(ix, cx);
                    },
                )),
            );
        } else if let Some((pl_ix, row_ix)) = playlist_row {
            body = body.child(separator()).child(
                menu_row(sheet, "menu-remove-pl", "Remove from playlist", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_from_user_playlist(pl_ix, row_ix, cx);
                    }),
                ),
            );
        } else if self.library_store.standalone_files.contains(&path) {
            let rm_path = path.clone();
            body = body.child(separator()).child(
                menu_row(sheet, "menu-remove-lib", "Remove from library", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_standalone_from_library(&rm_path, cx);
                    }),
                ),
            );
        }

        // There's room for all of them there, however many there are.
        if sheet {
            body = add_playlists(body, cx);
        }
        Some(self.float_menu(body, position, cx))
    }

    fn render_album_menu(&self, key: &AlbumKey, cx: &mut Context<Self>) -> Stateful<Div> {
        let sheet = self.menu_sheet.is_some();
        let album = self.view_cache.album(key);
        let songs = album.map_or_else(Arc::default, |album| album.track_indices.clone());
        let paths: Vec<PathBuf> = songs
            .iter()
            .filter_map(|&ix| self.library_tracks.get(ix).map(|track| track.path.clone()))
            .collect();
        let (to_play, to_shuffle, to_queue) = (songs.clone(), songs.clone(), songs);
        let cover_of = key.clone();
        let artist = album
            .filter(|album| album.artist.as_ref() != library::UNKNOWN_ARTIST)
            .map(|album| album.artist.to_lowercase())
            // Its page may be the one that's open.
            .filter(|artist| {
                self.context_menu.is_none() || self.nav != NavView::ArtistDetail(artist.clone())
            });
        let body = menu_box(sheet)
            .child(
                menu_row(sheet, "album-menu-play", "Play", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.play_library_list(&to_play, 0, cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "album-menu-shuffle", "Shuffle", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.shuffle_library_list(&to_shuffle, cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "album-menu-queue", "Add to queue", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.enqueue_library_indices(&to_queue, cx);
                    },
                )),
            )
            .child(separator())
            .when_some(artist, |d, artist| {
                d.child(
                    menu_row(sheet, "album-menu-artist", "Go to artist", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.navigate(NavView::ArtistDetail(artist.clone()), cx);
                        }),
                    ),
                )
            })
            .child(
                menu_row(sheet, "album-menu-cover", "Change cover", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.open_album_cover_editor(&cover_of, cx);
                    },
                )),
            )
            .child(separator());
        self.add_playlist_rows(body, &paths, None, None, cx)
    }

    fn render_artist_menu(&self, key: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let sheet = self.menu_sheet.is_some();
        let songs = self.view_cache.songs_of_artist_arc(key);
        let (to_play, to_shuffle, to_queue) = (songs.clone(), songs.clone(), songs);
        let picture_of = PictureOf::Artist(key.to_string());
        menu_box(sheet)
            .child(
                menu_row(sheet, "artist-menu-play", "Play", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.play_library_list(&to_play, 0, cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "artist-menu-shuffle", "Shuffle", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.shuffle_library_list(&to_shuffle, cx);
                    },
                )),
            )
            .child(
                menu_row(sheet, "artist-menu-queue", "Add to queue", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.enqueue_library_indices(&to_queue, cx);
                    },
                )),
            )
            .child(separator())
            .child(
                menu_row(sheet, "artist-menu-picture", "Change picture", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.edit_picture(picture_of.clone(), cx);
                        cx.notify();
                    }),
                ),
            )
    }

    /// The menu for several selected songs.
    fn render_selection_menu(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return None;
        }
        let sheet = self.menu_sheet.is_some();
        let in_queue = self.nav == NavView::Queue;
        let open_playlist = match self.nav {
            NavView::Playlist(ix) => Some(ix),
            _ => None,
        };
        let all_favorites = paths
            .iter()
            .all(|p| self.library_store.favorites.contains(p));

        let body = menu_box(sheet)
            .child(menu_label(
                sheet,
                format!("{} selected", format_count(paths.len(), "song")),
            ))
            .when(!in_queue, |d| {
                d.child(
                    menu_row(sheet, "menu-play", "Play", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.context_menu = None;
                            this.play_paths(this.selected_paths(), cx);
                        },
                    )),
                )
            })
            .child(
                menu_row(sheet, "menu-play-next", "Play next", false).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.context_menu = None;
                        this.play_selection_next(cx);
                    },
                )),
            )
            .when(!in_queue, |d| {
                d.child(
                    menu_row(sheet, "menu-enqueue", "Add to queue", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.context_menu = None;
                            this.enqueue_paths(this.selected_paths(), cx);
                        },
                    )),
                )
            })
            .child(
                menu_row(
                    sheet,
                    "menu-fav",
                    if all_favorites {
                        "Remove from favorites"
                    } else {
                        "Add to favorites"
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.set_favorites(&this.selected_paths(), !all_favorites, cx);
                })),
            )
            .child(separator());
        let body = self.add_playlist_rows(body, &paths, open_playlist, None, cx);

        let remove = if in_queue {
            "Remove from queue"
        } else if open_playlist.is_some() {
            "Remove from playlist"
        } else {
            return Some(body);
        };
        Some(
            body.child(separator())
                .child(
                    menu_row(sheet, "menu-remove", remove, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.context_menu = None;
                            this.remove_selection(cx);
                        },
                    )),
                ),
        )
    }

    /// Favorites as one of the playlists a song can be added to.
    fn favorites_row(&self, path: &PathBuf, cx: &mut Context<Self>) -> Stateful<Div> {
        let has = self.library_store.favorites.contains(path);
        let path = path.clone();
        let sheet = self.menu_sheet.is_some();
        playlist_row(
            sheet,
            "menu-add-fav",
            favorites_cover(cover_size(sheet)),
            "Favorites".into(),
            has,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.context_menu = None;
            this.toggle_favorite_path(&path, cx);
        }))
    }

    /// `first`, every playlist but the open one, checked if it has all of `paths`,
    /// and "New playlist". The list scrolls when there are many.
    fn add_playlist_rows(
        &self,
        body: Stateful<Div>,
        paths: &[PathBuf],
        open_playlist: Option<usize>,
        first: Option<Stateful<Div>>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sheet = self.menu_sheet.is_some();
        let playlists = self.library_store.playlists.iter().enumerate();
        let playlists =
            playlists
                .filter(|(ix, _)| open_playlist != Some(*ix))
                .map(|(pl_ix, pl)| {
                    let has_all = paths.iter().all(|p| pl.tracks.contains(p));
                    let name = if pl.name.is_empty() {
                        "Untitled".to_string()
                    } else {
                        pl.name.clone()
                    };
                    let grid = self.view_cache.playlist_grid_thumbs.get(pl_ix);
                    let picture = pl.custom_cover();
                    let cover = render_playlist_cover_box(
                        pl,
                        grid.map_or(&[], Vec::as_slice),
                        picture.and_then(|cover| self.custom_covers.get(&cover).cloned()),
                        cover_size(sheet),
                    );
                    let paths = paths.to_vec();
                    playlist_row(sheet, ("menu-add-pl", pl_ix), cover, name, has_all).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.toggle_paths_in_playlist(pl_ix, paths.clone(), cx);
                        }),
                    )
                });
        let rows: Vec<_> = first.into_iter().chain(playlists).collect();
        let new_playlist = paths.to_vec();
        body.when(!rows.is_empty(), |d| {
            d.child(menu_label(sheet, "Add to playlist")).child(
                div()
                    .id("menu-playlists-scroll")
                    // In a short window, the whole menu scrolls.
                    .flex_none()
                    .when(!sheet, |d| d.max_h(px(scaled(184.))).overflow_y_scroll())
                    .flex()
                    .flex_col()
                    .children(rows),
            )
        })
        .child(
            playlist_row(
                sheet,
                "menu-new-pl",
                plus_tile(cover_size(sheet)),
                "New playlist".into(),
                false,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.context_menu = None;
                this.create_playlist(Some(new_playlist.clone()), cx);
            })),
        )
    }

    /// Put a menu at the pointer, above everything else, until a click
    /// lands outside it.
    fn float_menu(
        &self,
        body: Stateful<Div>,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(sheet) = &self.menu_sheet {
            return self.place_menu_sheet(sheet, body, cx);
        }
        let max_h = (self.window_height - 24.).max(200.);
        // The name of a playlist can be long.
        let max_w = (self.window_width - 24.).clamp(200., scaled(400.));
        let body = body
            .max_h(px(max_h))
            .max_w(px(max_w))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(body),
        )
        .with_priority(1)
        .into_any_element()
    }
}

fn menu_box(sheet: bool) -> Stateful<Div> {
    if sheet {
        return div().id("context-menu").py_1().flex().flex_col();
    }
    div()
        .id("context-menu")
        .occlude()
        .min_w(px(scaled(230.)))
        .p_1()
        .flex()
        .flex_col()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(Hsla::from(rgb(TRACK_BG)))
        .rounded(px(CORNER))
        .shadow_lg()
}

/// A row of a menu, which is large enough for a finger on a `sheet`.
fn menu_row(
    sheet: bool,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    danger: bool,
) -> Stateful<Div> {
    menu_row_el(id, label, danger).when(sheet, |d| {
        d.flex_none().h(px(46.)).px_4().rounded_none().text_base()
    })
}

/// How large the covers of playlists are in a menu.
fn cover_size(sheet: bool) -> f32 {
    if sheet { 36. } else { scaled(22.) }
}

/// In place of the cover of a playlist that's yet to be made.
fn plus_tile(size: f32) -> Div {
    div()
        .size(px(size))
        .flex_none()
        .rounded(px(CORNER))
        .bg(rgb(BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Plus, size * 0.5, MUTED))
}

/// A playlist to add songs to, checked if it has them.
fn playlist_row(
    sheet: bool,
    id: impl Into<ElementId>,
    cover: Div,
    name: String,
    has: bool,
) -> Stateful<Div> {
    menu_row(sheet, id, "", false)
        .when(sheet, |d| d.h(px(52.)))
        .child(cover.map(|d| if sheet { d.mr_3() } else { d.mr_2() }))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .when(has, |d| {
            d.child(icon(Icon::Check, 15., palette().accent).ml_2())
        })
}

fn menu_label(sheet: bool, text: impl Into<SharedString>) -> Div {
    div()
        .map(|d| if sheet { d.px_4() } else { d.px_3() })
        .pt_1()
        .pb_0p5()
        .text_xs()
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn separator() -> Div {
    div().flex_none().h(px(1.)).mx_2().my_1().bg(rgb(TRACK_BG))
}
