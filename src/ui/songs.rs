//! The Songs and Favorites views, and the track list albums and artists share.

use gpui::{
    AnyElement, ClickEvent, Context, Div, MouseButton, MouseDownEvent, Point, ScrollEvent,
    SharedString, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ContextTarget, NavView, ScrollTarget},
    },
    format::format_time,
    library::{self, SongSort, UNKNOWN_ALBUM},
    settings::palette,
    theme::{
        ALBUM_WIDTH, BG, BUTTON, CORNER, DIM, MUTED, ROW_HOVER, SELECTED, TEXT, TITLE_MIN_WIDTH,
        TRACK_BG, row_height, scaled, thumb_size, with_alpha,
    },
    ui::{
        icons::{Icon, icon},
        widgets::{DraggedTrack, empty_placeholder, playing_marker, thumbnail},
    },
};

impl MusicPlayer {
    pub(crate) fn render_songs_view(
        &self,
        favorites_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let indices = self.cached_visible_song_indices().to_vec();
        if indices.is_empty() {
            return if favorites_only && self.library_store.favorites.is_empty() {
                empty_placeholder(
                    "No favorites yet",
                    "Click a song's heart, or press F while it plays.",
                )
            } else {
                self.no_matches(if favorites_only { "favorites" } else { "songs" })
            };
        }

        let sort_bar = self.render_sort_header(indices.len(), cx);
        let list = self.render_library_track_list(indices, false, favorites_only, None, cx);

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(sort_bar)
            .child(list)
            .into_any_element()
    }

    fn render_sort_header(&self, count: usize, cx: &mut Context<Self>) -> Div {
        let current_sort = self.settings.song_sort;
        let asc = self.settings.song_sort_asc;
        let digits = count.max(1).ilog10() + 1;
        let num_width = (digits as f32 * 10.).max(24.);

        let col_btn =
            |id: &'static str, label: &'static str, sort: SongSort, cx: &mut Context<Self>| {
                let active = current_sort == sort;
                let arrow = if asc { Icon::ArrowUp } else { Icon::ArrowDown };
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(if active { TEXT } else { MUTED }))
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .child(label)
                    .when(active, |d| d.child(icon(arrow, 13., TEXT)))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_song_sort(sort, cx)))
            };

        div()
            .flex()
            .items_center()
            .gap_3()
            .pl_3()
            .pr_7()
            .h(px(scaled(36.)))
            .border_b_1()
            .border_color(with_alpha(TRACK_BG, 0.7))
            .bg(rgb(BG))
            .child(
                div()
                    .w(px(num_width))
                    .flex_none()
                    .text_center()
                    .text_xs()
                    .text_color(rgb(DIM))
                    .child("#"),
            )
            .child(div().w(px(thumb_size())).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w(px(scaled(TITLE_MIN_WIDTH)))
                    .flex()
                    .items_center()
                    .gap_5()
                    .child(col_btn("sort-title", "Title", SongSort::Title, cx))
                    .child(col_btn("sort-artist", "Artist", SongSort::Artist, cx))
                    .child(col_btn("sort-added", "Added", SongSort::Added, cx)),
            )
            .child(div().w(px(scaled(ALBUM_WIDTH))).min_w_0().child(col_btn(
                "sort-album",
                "Album",
                SongSort::Album,
                cx,
            )))
            .child(div().w(px(scaled(64.))).flex_none())
            .child(
                div()
                    .w(px(scaled(54.)))
                    .whitespace_nowrap()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(col_btn("sort-duration", "Time", SongSort::Duration, cx)),
            )
    }

    /// Virtualized track list used by Songs, Favorites, Album Detail, and Artist Detail.
    pub(crate) fn render_library_track_list(
        &self,
        indices: Vec<usize>,
        use_album_track_numbers: bool,
        favorites_source: bool,
        playlist_context: Option<usize>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = indices.len();
        let multi_disc = use_album_track_numbers && {
            let mut discs = std::collections::BTreeSet::new();
            for &ix in &indices {
                discs.insert(self.library_tracks[ix].disc_number.unwrap_or(1));
            }
            discs.len() > 1
        };
        let digits = count.max(1).ilog10() + 1;
        let num_width = if multi_disc {
            44.
        } else {
            (digits as f32 * 10.).max(28.)
        };
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let playing_path = self.playing_track_path();
        let indices_for_play = indices.clone();
        let selected_count = self.selected_rows().len();

        let list = uniform_list(
            "library-tracks",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|row_ix| {
                        let lib_ix = indices[row_ix];
                        let track = &this.library_tracks[lib_ix];
                        let path = track.path.clone();
                        let is_current = playing_path.as_deref() == Some(path.as_path());
                        let is_fav = this.library_store.favorites.contains(&path);
                        let row_key = RowKey::Song(path.clone());
                        let is_selected = this.selection.contains(&row_key);
                        let (key_1, key_2, key_3) =
                            (row_key.clone(), row_key.clone(), row_key.clone());
                        let drag_row = row_key.clone();
                        let menu_here =
                            this.context_menu.as_ref().is_some_and(|m| match &m.target {
                                ContextTarget::Library {
                                    path: p,
                                    playlist_row,
                                } => {
                                    p == &path
                                        && *playlist_row == playlist_context.map(|pl| (pl, row_ix))
                                }
                                ContextTarget::Queue(_)
                                | ContextTarget::Selected
                                | ContextTarget::SidebarPlaylist(_) => false,
                            });

                        let is_playing_now = is_current && this.is_playing();
                        let marker = if is_playing_now {
                            Some(Icon::Play)
                        } else if is_current && this.active {
                            Some(Icon::Pause)
                        } else {
                            None
                        };

                        let num_label: SharedString = if use_album_track_numbers {
                            let tn = track.track_number.unwrap_or((row_ix + 1) as u32);
                            if multi_disc {
                                let dn = track.disc_number.unwrap_or(1);
                                format!("{dn}-{tn:02}").into()
                            } else {
                                format!("{tn}").into()
                            }
                        } else {
                            format!("{}", row_ix + 1).into()
                        };

                        let album_label: SharedString =
                            track.album.clone().unwrap_or_else(|| UNKNOWN_ALBUM.into());
                        let has_real_album = track.album.is_some();
                        let album_key = library::album_key_for(track);
                        let has_real_artist = track.artist.is_some();
                        let artist_key = library::artist_key_for(track);
                        let artist_label: SharedString = if track.tags_loaded {
                            track.display_artist().to_string().into()
                        } else {
                            "".into()
                        };
                        let drag_title = track.title.clone();
                        let drag_artist = track.artist.clone();
                        let drag_path = path.clone();

                        let play_list = indices_for_play.clone();
                        let play_btn_list = indices_for_play.clone();
                        let right_click_path = path.clone();
                        let more_path = path.clone();
                        let fav_path = path.clone();
                        let row_group: SharedString = format!("lib-tr-{row_ix}").into();

                        div()
                            .id(("lib-row", row_ix))
                            .group(row_group.clone())
                            .flex()
                            .items_center()
                            .gap_3()
                            .w_full()
                            .h(px(row_height()))
                            .pl_3()
                            .pr_7()
                            .cursor_pointer()
                            .when(is_current, |d| d.bg(rgb(SELECTED)))
                            .when(!is_current && menu_here, |d| d.bg(rgb(ROW_HOVER)))
                            .when(!is_current && !is_selected, |d| {
                                d.hover(|s| s.bg(rgb(ROW_HOVER)))
                            })
                            .when(is_selected, |d| d.bg(rgb(palette().tint)))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.open_context_menu(
                                        ContextTarget::Library {
                                            path: right_click_path.clone(),
                                            playlist_row: playlist_context.map(|pl| (pl, row_ix)),
                                        },
                                        ev.position,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .id(("lib-num-play", row_ix))
                                    .relative()
                                    .w(px(num_width))
                                    .h(px(scaled(32.)))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(CORNER))
                                    .text_sm()
                                    .text_color(rgb(if is_current {
                                        palette().accent
                                    } else {
                                        MUTED
                                    }))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                    )
                                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                        cx.stop_propagation();
                                        if this.click_selects(&key_1, ev, cx) {
                                            return;
                                        }
                                        if is_current && this.active {
                                            this.toggle_play(cx);
                                        } else if favorites_source {
                                            this.play_favorites_list(
                                                &play_btn_list,
                                                row_ix,
                                                false,
                                                cx,
                                            );
                                        } else {
                                            this.play_library_list(&play_btn_list, row_ix, cx);
                                        }
                                    }))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .group_hover(row_group.clone(), |s| s.opacity(0.))
                                            .map(|d| match marker {
                                                Some(Icon::Play) => d.child(playing_marker(
                                                    anim_t,
                                                    palette().accent,
                                                )),
                                                Some(m) => d.child(icon(m, 14., palette().accent)),
                                                None => d.child(num_label),
                                            }),
                                    )
                                    .child(
                                        div()
                                            .absolute()
                                            .inset_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .opacity(0.)
                                            .group_hover(row_group.clone(), |s| s.opacity(1.))
                                            .child(icon(
                                                if is_playing_now {
                                                    Icon::Pause
                                                } else {
                                                    Icon::Play
                                                },
                                                15.,
                                                if is_current { palette().accent } else { TEXT },
                                            )),
                                    ),
                            )
                            .child(thumbnail(track.thumb.clone(), thumb_size()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(scaled(TITLE_MIN_WIDTH)))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .truncate()
                                            .text_color(rgb(if is_current {
                                                palette().hover
                                            } else {
                                                TEXT
                                            }))
                                            .child(track.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .id(("lib-artist", row_ix))
                                            .self_start()
                                            .max_w_full()
                                            .truncate()
                                            .text_sm()
                                            .text_color(rgb(if has_real_artist {
                                                MUTED
                                            } else {
                                                DIM
                                            }))
                                            .when(has_real_artist, |el| {
                                                el.hover(|s| s.text_color(rgb(TEXT)))
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|_, _, _, cx| {
                                                            cx.stop_propagation();
                                                        }),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, ev: &ClickEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            if this.click_selects(&key_2, ev, cx) {
                                                                return;
                                                            }
                                                            this.navigate(
                                                                NavView::ArtistDetail(
                                                                    artist_key.clone(),
                                                                ),
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .child(artist_label),
                                    ),
                            )
                            .when(!use_album_track_numbers, |d| {
                                d.child(
                                    div()
                                        .id(("row-album", row_ix))
                                        .w(px(scaled(ALBUM_WIDTH)))
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                                        .when(has_real_album, |el| {
                                            el.hover(|s| s.text_color(rgb(TEXT)))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|_, _, _, cx| {
                                                        cx.stop_propagation();
                                                    }),
                                                )
                                                .on_click(cx.listener(
                                                    move |this, ev: &ClickEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        if this.click_selects(&key_3, ev, cx) {
                                                            return;
                                                        }
                                                        this.navigate(
                                                            NavView::AlbumDetail(album_key.clone()),
                                                            cx,
                                                        );
                                                    },
                                                ))
                                        })
                                        .child(album_label),
                                )
                            })
                            .child(
                                div()
                                    .w(px(scaled(64.)))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(("fav-lib", row_ix))
                                            .size(px(scaled(30.)))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(CORNER))
                                            .when(!is_fav, |d| {
                                                d.opacity(0.).group_hover(row_group.clone(), |s| {
                                                    s.opacity(1.)
                                                })
                                            })
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .child(icon(
                                                if is_fav {
                                                    Icon::HeartFilled
                                                } else {
                                                    Icon::Heart
                                                },
                                                16.,
                                                if is_fav { palette().accent } else { MUTED },
                                            ))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_favorite_path(&fav_path, cx);
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id(("more-lib", row_ix))
                                            .size(px(scaled(30.)))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(CORNER))
                                            .opacity(if menu_here { 1. } else { 0. })
                                            .group_hover(row_group, |s| s.opacity(1.))
                                            .hover(|s| s.bg(rgb(BUTTON)))
                                            .child(icon(Icon::More, 16., MUTED))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, _, cx| {
                                                        cx.stop_propagation();
                                                        this.open_context_menu(
                                                            ContextTarget::Library {
                                                                path: more_path.clone(),
                                                                playlist_row: playlist_context
                                                                    .map(|pl| (pl, row_ix)),
                                                            },
                                                            ev.position,
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                            .on_click(|_, _, cx| cx.stop_propagation()),
                                    ),
                            )
                            .child(
                                div()
                                    .w(px(scaled(54.)))
                                    .whitespace_nowrap()
                                    .flex_none()
                                    .text_right()
                                    .text_sm()
                                    .text_color(rgb(MUTED))
                                    .child(track.duration.map(format_time).unwrap_or_default()),
                            )
                            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                                if this.click_selects(&row_key, ev, cx) {
                                    return;
                                }
                                if favorites_source {
                                    this.play_favorites_list(&play_list, row_ix, false, cx);
                                } else {
                                    this.play_library_list(&play_list, row_ix, cx);
                                }
                            }))
                            .on_drag(
                                DraggedTrack {
                                    row: drag_row,
                                    ix: row_ix,
                                    path: drag_path,
                                    count: if is_selected { selected_count } else { 1 },
                                    reorderable: false,
                                    title: drag_title,
                                    artist: drag_artist,
                                    grab: Point::default(),
                                },
                                |dragged, grab, _, cx| {
                                    let mut card = dragged.clone();
                                    card.grab = grab;
                                    cx.new(|_| card)
                                },
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.library_scroll)
        .flex_1()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.library_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(list.into_any_element(), ScrollTarget::Library, cx)
    }
}
