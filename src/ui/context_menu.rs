//! Right-click menus.

use gpui::{
    AnyElement, ClipboardItem, Context, Hsla, anchored, deferred, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView},
    },
    library::{self, PlaylistCoverMode},
    settings::palette,
    theme::{DIM, MUTED, PANEL, ROW_HOVER, TEXT, TRACK_BG},
    ui::{
        icons::{Icon, icon},
        playlist_cover::render_playlist_cover_box,
        widgets::menu_row_el,
    },
};

impl MusicPlayer {
    /// Floating right-click menu for a Library track, Queue entry, or Sidebar playlist.
    pub(crate) fn render_context_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.context_menu.as_ref()?;
        let target = menu.target.clone();
        let position = menu.position;
        let separator = || div().h(px(1.)).mx_2().my_1().bg(rgb(TRACK_BG));

        if let ContextTarget::SidebarPlaylist(pl_ix) = target {
            let pl = self.library_store.playlists.get(pl_ix)?;
            let name = if pl.name.is_empty() {
                "Untitled".to_string()
            } else {
                pl.name.clone()
            };
            let pl_icon = pl.icon;
            let count = pl.tracks.len();
            let subtitle = format!("{count} {}", if count == 1 { "song" } else { "songs" });
            let paths_play = pl.tracks.clone();
            let paths_shuffle = pl.tracks.clone();
            let paths_queue = pl.tracks.clone();
            let grid_thumbs = self
                .view_cache
                .playlist_grid_thumbs
                .get(pl_ix)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let custom_img = match &pl.cover_mode {
                PlaylistCoverMode::Image(path) => self.playlist_custom_covers.get(path).cloned(),
                _ => None,
            };
            let header_badge = render_playlist_cover_box(pl, grid_thumbs, custom_img, 28., 6.);

            let body = div()
                .id("context-menu")
                .occlude()
                .min_w(px(215.))
                .p_1()
                .flex()
                .flex_col()
                .bg(rgb(PANEL))
                .border_1()
                .border_color(Hsla::from(rgb(TRACK_BG)))
                .rounded_lg()
                .shadow_lg()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .px_3()
                        .pt_1()
                        .pb_1p5()
                        .max_w(px(235.))
                        .child(header_badge)
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .child(name),
                                )
                                .child(div().text_xs().text_color(rgb(MUTED)).child(subtitle)),
                        ),
                )
                .when(!paths_play.is_empty(), |d| {
                    d.child(separator())
                        .child(
                            menu_row_el("pl-menu-play", Icon::Play, "Play", false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.play_playlist(pl_ix, &paths_play, 0, false, cx);
                                }),
                            ),
                        )
                        .child(
                            menu_row_el("pl-menu-shuffle", Icon::Shuffle, "Shuffle", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.play_playlist(pl_ix, &paths_shuffle, 0, true, cx);
                                })),
                        )
                        .child(
                            menu_row_el("pl-menu-queue", Icon::Queue, "Add to queue", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.enqueue_paths(paths_queue.clone(), cx);
                                })),
                        )
                })
                .child(separator())
                .child(
                    menu_row_el("pl-menu-icon", pl_icon.icon(), "Customize cover…", false)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.navigate(NavView::Playlist(pl_ix), cx);
                            this.picking_playlist_icon = Some(pl_ix);
                            cx.notify();
                        })),
                )
                .child(
                    menu_row_el("pl-menu-rename", Icon::Edit, "Rename", false).on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.context_menu = None;
                            this.start_renaming_playlist(pl_ix, window, cx);
                        }),
                    ),
                )
                .child(
                    menu_row_el("pl-menu-dup", Icon::Copy, "Duplicate", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.duplicate_playlist(pl_ix, cx);
                        }),
                    ),
                )
                .child(separator())
                .child(
                    menu_row_el("pl-menu-delete", Icon::Trash, "Delete playlist", true).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.delete_playlist(pl_ix, cx);
                        }),
                    ),
                )
                .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));

            return Some(
                deferred(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.))
                        .child(body),
                )
                .with_priority(1)
                .into_any_element(),
            );
        }

        let (path, title, artist, album_key, artist_key, queue_ix, playlist_row) = match &target {
            ContextTarget::Queue(ix) => {
                let t = self.tracks.get(*ix)?;
                let lib = self
                    .library_by_path
                    .get(&t.path)
                    .map(|&i| &self.library_tracks[i]);
                (
                    t.path.clone(),
                    t.title.clone(),
                    t.artist.clone(),
                    lib.filter(|l| l.album.is_some())
                        .map(library::album_key_for),
                    lib.filter(|l| l.artist.is_some())
                        .map(library::artist_key_for),
                    Some(*ix),
                    None,
                )
            }
            ContextTarget::Library { path, playlist_row } => {
                let lib = self
                    .library_by_path
                    .get(path)
                    .map(|&i| &self.library_tracks[i]);
                let title = lib
                    .map(|l| l.title.clone())
                    .unwrap_or_else(|| crate::files::file_title(path).into());
                let artist = lib.and_then(|l| l.artist.clone());
                (
                    path.clone(),
                    title,
                    artist,
                    lib.filter(|l| l.album.is_some())
                        .map(library::album_key_for),
                    lib.filter(|l| l.artist.is_some())
                        .map(library::artist_key_for),
                    None,
                    *playlist_row,
                )
            }
            ContextTarget::SidebarPlaylist(_) => unreachable!(),
        };

        let is_playing_this = match queue_ix {
            Some(ix) => self.current == Some(ix) && self.active,
            None => self.playing_track_path().as_deref() == Some(path.as_path()) && self.active,
        };
        let paused = self
            .engine
            .as_ref()
            .is_some_and(super::super::audio::engine::AudioEngine::is_paused);
        let (play_icon, play_label) = match (is_playing_this, paused) {
            (true, false) => (Icon::Pause, "Pause"),
            (true, true) => (Icon::Play, "Resume"),
            _ => (Icon::Play, "Play"),
        };
        let is_fav = self.library_store.favorites.contains(&path);

        let header = div()
            .flex()
            .flex_col()
            .px_3()
            .pt_1()
            .pb_1p5()
            .max_w(px(250.))
            .child(
                div()
                    .truncate()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when_some(artist, |d, a| {
                d.child(div().truncate().text_xs().text_color(rgb(MUTED)).child(a))
            });

        let play_path = path.clone();
        let next_path = path.clone();
        let enqueue_path = path.clone();
        let fav_path = path.clone();
        let info_path = path.clone();
        let edit_path = path.clone();
        let reveal_path = path.clone();
        let copy_path = path.clone();
        let new_pl_path = path.clone();

        let mut body = div()
            .id("context-menu")
            .occlude()
            .min_w(px(230.))
            .p_1()
            .flex()
            .flex_col()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .rounded_lg()
            .shadow_lg()
            .child(header)
            .child(separator())
            .child(
                menu_row_el("menu-play", play_icon, play_label, false).on_click(cx.listener(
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
                menu_row_el("menu-play-next", Icon::Next, "Play next", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        if let Some(ix) = queue_ix {
                            this.play_next(ix, cx);
                        } else {
                            this.queue_path_next(next_path.clone(), cx);
                        }
                    }),
                ),
            )
            .when(queue_ix.is_none(), |d| {
                d.child(
                    menu_row_el("menu-enqueue", Icon::Queue, "Add to queue", false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.context_menu = None;
                            this.enqueue_paths(vec![enqueue_path.clone()], cx);
                        }),
                    ),
                )
            })
            .child(
                menu_row_el(
                    "menu-fav",
                    if is_fav {
                        Icon::HeartFilled
                    } else {
                        Icon::Heart
                    },
                    if is_fav {
                        "Remove from Favorites"
                    } else {
                        "Add to Favorites"
                    },
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.toggle_favorite_path(&fav_path, cx);
                })),
            );

        if album_key.is_some() || artist_key.is_some() {
            body =
                body.child(separator())
                    .when_some(album_key, |d, ak| {
                        d.child(
                            menu_row_el("menu-go-album", Icon::Disc, "Go to album", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                })),
                        )
                    })
                    .when_some(artist_key, |d, ark| {
                        d.child(
                            menu_row_el("menu-go-artist", Icon::Users, "Go to artist", false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.context_menu = None;
                                    this.navigate(NavView::ArtistDetail(ark.clone()), cx);
                                })),
                        )
                    });
        }

        // Add / toggle in ALL playlists (scrollable when you have many, with a
        // checkmark showing which playlists already contain this song).
        body = body.child(separator());
        if !self.library_store.playlists.is_empty() {
            let p_acc = palette().accent;
            let mut pl_scroll = div()
                .id("menu-playlists-scroll")
                .max_h(px(184.))
                .overflow_y_scroll()
                .flex()
                .flex_col();
            let mut any_row = false;
            for (pl_ix, pl) in self.library_store.playlists.iter().enumerate() {
                if playlist_row.is_some_and(|(cur_pl, _)| cur_pl == pl_ix) {
                    continue;
                }
                any_row = true;
                let in_pl = pl.tracks.contains(&path);
                let pl_name = if pl.name.is_empty() {
                    "Untitled".to_string()
                } else {
                    pl.name.clone()
                };
                let toggle_path = path.clone();
                let row = div()
                    .id(("menu-add-pl", pl_ix))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .h(px(34.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(if in_pl { p_acc } else { TEXT }))
                    .hover(|s| s.bg(rgb(ROW_HOVER)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .child(icon(pl.icon.icon(), 16., if in_pl { p_acc } else { MUTED }))
                            .child(div().truncate().child(pl_name)),
                    )
                    .when(in_pl, |d| d.child(icon(Icon::Check, 15., p_acc)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.toggle_path_in_playlist(pl_ix, toggle_path.clone(), cx);
                    }));
                pl_scroll = pl_scroll.child(row);
            }
            if any_row {
                body = body
                    .child(
                        div()
                            .px_3()
                            .pt_1()
                            .pb_0p5()
                            .text_xs()
                            .text_color(rgb(DIM))
                            .child("Playlists"),
                    )
                    .child(pl_scroll);
            }
        }
        body = body.child(
            menu_row_el("menu-new-pl", Icon::Plus, "New playlist with song", false).on_click(
                cx.listener(move |this, _, _, cx| {
                    this.context_menu = None;
                    this.create_playlist(Some(vec![new_pl_path.clone()]), cx);
                }),
            ),
        );

        body = body
            .child(separator())
            .child(
                menu_row_el("menu-edit", Icon::Edit, "Edit tags and cover…", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.open_tag_editor(edit_path.clone(), cx);
                    }),
                ),
            )
            .child(
                menu_row_el("menu-info", Icon::Info, "Track info…", false).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.context_menu = None;
                        this.open_track_info(info_path.clone(), cx);
                    },
                )),
            )
            .child(
                menu_row_el("menu-reveal", Icon::Folder, "Show in folder", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        cx.reveal_path(&reveal_path);
                        cx.notify();
                    }),
                ),
            )
            .child(
                menu_row_el("menu-copy", Icon::Copy, "Copy file path", false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            copy_path.display().to_string(),
                        ));
                        cx.notify();
                    }),
                ),
            );

        if let Some(ix) = queue_ix {
            body = body.child(separator()).child(
                menu_row_el("menu-remove-q", Icon::Trash, "Remove from queue", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_track(ix, cx);
                    }),
                ),
            );
        } else if let Some((pl_ix, row_ix)) = playlist_row {
            body = body.child(separator()).child(
                menu_row_el("menu-remove-pl", Icon::Trash, "Remove from playlist", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_from_user_playlist(pl_ix, row_ix, cx);
                    }),
                ),
            );
        } else if self.library_store.standalone_files.contains(&path) {
            let rm_path = path.clone();
            body = body.child(separator()).child(
                menu_row_el("menu-remove-lib", Icon::Trash, "Remove from library", true).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.context_menu = None;
                        this.remove_standalone_from_library(&rm_path, cx);
                    }),
                ),
            );
        }

        let body =
            body.on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_context_menu(cx)));

        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.))
                    .child(body),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
