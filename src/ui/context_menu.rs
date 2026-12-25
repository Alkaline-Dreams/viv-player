//! Right-click menus.

use std::path::PathBuf;

use gpui::{
    AnyElement, ClipboardItem, Context, Div, Hsla, Pixels, Point, SharedString, Stateful, anchored,
    deferred, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView},
    },
    format::format_count,
    library,
    settings::palette,
    theme::{CORNER, MUTED, PANEL, TEXT, TRACK_BG, button_hover, scaled},
    ui::{
        icons::{Icon, icon},
        widgets::menu_row_el,
    },
};

impl MusicPlayer {
    /// Floating right-click menu for a Library track, Queue entry, the playing song, or
    /// Sidebar playlist.
    pub(crate) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let target = menu.target.clone();
        let position = menu.position;

        if let ContextTarget::SidebarPlaylist(pl_ix) = target {
            self.library_store.playlists.get(pl_ix)?;
            let paths_play = self.playlist_songs(pl_ix);
            let has_songs = !paths_play.is_empty();
            let paths_shuffle = paths_play.clone();
            let paths_queue = paths_play.clone();
            let body =
                menu_box()
                    .when(has_songs, |d| {
                        d.child(
                            menu_row_el("pl-menu-play", "Play", false).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.play_playlist(pl_ix, &paths_play, 0, false, cx);
                                },
                            )),
                        )
                        .child(menu_row_el("pl-menu-shuffle", "Shuffle", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.play_playlist(pl_ix, &paths_shuffle, 0, true, cx);
                            }),
                        ))
                        .child(
                            menu_row_el("pl-menu-queue", "Add to queue", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.enqueue_paths(paths_queue.clone(), cx);
                                }),
                            ),
                        )
                        .child(separator())
                    })
                    .child(menu_row_el("pl-menu-icon", "Change cover", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.navigate(NavView::Playlist(pl_ix), cx);
                            this.picking_playlist_icon = Some(pl_ix);
                            cx.notify();
                        }),
                    ))
                    .child(
                        menu_row_el("pl-menu-rename", "Rename", false).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.context_menu = None;
                                this.start_renaming_playlist(pl_ix, window, cx);
                            },
                        )),
                    )
                    .child(
                        menu_row_el("pl-menu-dup", "Duplicate", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.context_menu = None;
                                this.duplicate_playlist(pl_ix, cx);
                            },
                        )),
                    )
                    .when(has_songs, |d| {
                        d.child(menu_row_el("pl-menu-export", "Export", false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.context_menu = None;
                                this.export_playlist(pl_ix, cx);
                                cx.notify();
                            }),
                        ))
                    })
                    .child(separator())
                    .child(
                        menu_row_el("pl-menu-delete", "Delete", true).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.context_menu = None;
                                this.delete_playlist(pl_ix, cx);
                            },
                        )),
                    );
            return Some(self.float_menu(body, position, cx));
        }

        if target == ContextTarget::Selected {
            let body = self.render_selection_menu(cx)?;
            return Some(self.float_menu(body, position, cx));
        }

        let (path, queue_ix, playlist_row) = match &target {
            ContextTarget::Queue(id) => {
                let ix = self.tracks.iter().position(|t| t.id == *id)?;
                (self.tracks[ix].path.clone(), Some(ix), None)
            }
            ContextTarget::Library { path, playlist_row } => (path.clone(), None, *playlist_row),
            ContextTarget::Playing(path) => (path.clone(), None, None),
            ContextTarget::Selected | ContextTarget::SidebarPlaylist(_) => unreachable!(),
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

        let mut body =
            menu_box()
                .child(
                    menu_row_el("menu-play", play_label, false).on_click(cx.listener(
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
                    menu_row_el("menu-play-next", "Play next", false).on_click(cx.listener(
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
                    d.child(menu_row_el("menu-enqueue", "Add to queue", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.enqueue_paths(vec![enqueue_path.clone()], cx);
                        }),
                    ))
                })
                .child(
                    menu_row_el(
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
                    d.child(menu_row_el("menu-go-album", "Go to album", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                        }),
                    ))
                })
                .when_some(artist_key, |d, ark| {
                    d.child(
                        menu_row_el("menu-go-artist", "Go to artist", false).on_click(cx.listener(
                            move |this, _, _, cx| {
                                this.context_menu = None;
                                this.navigate(NavView::ArtistDetail(ark.clone()), cx);
                            },
                        )),
                    )
                });
        }

        body = self.add_playlist_rows(
            body.child(separator()),
            std::slice::from_ref(&path),
            playlist_row.map(|(pl_ix, _)| pl_ix),
            cx,
        );

        body = body
            .child(separator())
            .child(
                menu_row_el("menu-edit", "Edit tags and cover", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.open_tag_editor(edit_path.clone(), cx);
                    },
                )),
            )
            .child(
                menu_row_el("menu-info", "Song info", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.open_track_info(info_path.clone(), cx);
                    },
                )),
            )
            .child(
                menu_row_el("menu-reveal", "Show in folder", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        cx.reveal_path(&reveal_path);
                        cx.notify();
                    },
                )),
            )
            .child(
                menu_row_el("menu-copy", "Copy path", false).on_click(cx.listener(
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
                menu_row_el("menu-remove-q", "Remove from queue", true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_track(ix, cx);
                    },
                )),
            );
        } else if let Some((pl_ix, row_ix)) = playlist_row {
            body = body.child(separator()).child(
                menu_row_el("menu-remove-pl", "Remove from playlist", true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_from_user_playlist(pl_ix, row_ix, cx);
                    },
                )),
            );
        } else if self.library_store.standalone_files.contains(&path) {
            let rm_path = path.clone();
            body = body.child(separator()).child(
                menu_row_el("menu-remove-lib", "Remove from library", true).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_standalone_from_library(&rm_path, cx);
                    },
                )),
            );
        }

        Some(self.float_menu(body, position, cx))
    }

    /// The menu for several selected songs.
    fn render_selection_menu(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let paths = self.selected_paths();
        if paths.is_empty() {
            return None;
        }
        let in_queue = self.nav == NavView::Queue;
        let open_playlist = match self.nav {
            NavView::Playlist(ix) => Some(ix),
            _ => None,
        };
        let all_favorites = paths
            .iter()
            .all(|p| self.library_store.favorites.contains(p));

        let body =
            menu_box()
                .child(menu_label(format!(
                    "{} selected",
                    format_count(paths.len(), "song")
                )))
                .when(!in_queue, |d| {
                    d.child(
                        menu_row_el("menu-play", "Play", false).on_click(cx.listener(
                            |this, _, _, cx| {
                                this.context_menu = None;
                                this.play_paths(this.selected_paths(), cx);
                            },
                        )),
                    )
                })
                .child(
                    menu_row_el("menu-play-next", "Play next", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.context_menu = None;
                            this.play_selection_next(cx);
                        },
                    )),
                )
                .when(!in_queue, |d| {
                    d.child(menu_row_el("menu-enqueue", "Add to queue", false).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.context_menu = None;
                            this.enqueue_paths(this.selected_paths(), cx);
                        }),
                    ))
                })
                .child(
                    menu_row_el(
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
        let body = self.add_playlist_rows(body, &paths, open_playlist, cx);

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
                    menu_row_el("menu-remove", remove, true).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.context_menu = None;
                            this.remove_selection(cx);
                        },
                    )),
                ),
        )
    }

    /// Every playlist but the open one, checked if it has all of `paths`,
    /// and "New playlist". The list scrolls when there are many.
    fn add_playlist_rows(
        &self,
        body: Stateful<Div>,
        paths: &[PathBuf],
        open_playlist: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let others: Vec<_> = self
            .library_store
            .playlists
            .iter()
            .enumerate()
            .filter(|(ix, _)| open_playlist != Some(*ix))
            .map(|(pl_ix, pl)| {
                let has_all = paths.iter().all(|p| pl.tracks.contains(p));
                let name = if pl.name.is_empty() {
                    "Untitled".to_string()
                } else {
                    pl.name.clone()
                };
                let paths = paths.to_vec();
                div()
                    .id(("menu-add-pl", pl_ix))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .h(px(scaled(32.)))
                    .rounded(px(CORNER))
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(TEXT))
                    .hover(|s| s.bg(button_hover()))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .when(has_all, |d| {
                        d.child(icon(Icon::Check, 15., palette().accent))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.toggle_paths_in_playlist(pl_ix, paths.clone(), cx);
                    }))
            })
            .collect();
        let new_playlist = paths.to_vec();
        body.when(!others.is_empty(), |d| {
            d.child(menu_label("Add to playlist")).child(
                div()
                    .id("menu-playlists-scroll")
                    .max_h(px(scaled(184.)))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(others),
            )
        })
        .child(
            menu_row_el("menu-new-pl", "New playlist", false).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.context_menu = None;
                    this.create_playlist(Some(new_playlist.clone()), cx);
                },
            )),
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
        let max_h = (self.window_height - 24.).max(200.);
        let max_w = (self.window_width - 24.).max(200.);
        let margin = if self.compact_layout() {
            self.window_insets
                .bottom
                .max(self.window_insets.top)
                .min(px(48.))
                + px(8.)
        } else {
            px(8.)
        };
        let body = body
            .max_h(px(max_h))
            .max_w(px(max_w))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(margin)
                .child(body),
        )
        .with_priority(1)
        .into_any_element()
    }
}

fn menu_box() -> Stateful<Div> {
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

fn menu_label(text: impl Into<SharedString>) -> Div {
    div()
        .px_3()
        .pt_1()
        .pb_0p5()
        .text_xs()
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn separator() -> Div {
    div().h(px(1.)).mx_2().my_1().bg(rgb(TRACK_BG))
}
