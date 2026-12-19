//! The Queue view.

use gpui::{
    AnyElement, ClickEvent, Context, DragMoveEvent, MouseButton, MouseDownEvent, Point,
    ScrollEvent, SharedString, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ContextTarget, NavView, PlaylistDrag, ScrollTarget},
    },
    format::format_time,
    library::{self, UNKNOWN_ALBUM, UNKNOWN_ARTIST},
    settings::palette,
    theme::{
        ALBUM_WIDTH, BUTTON, CORNER, DIM, MUTED, ROW_HOVER, SELECTED, TEXT, TITLE_MIN_WIDTH,
        row_height, scaled, thumb_size,
    },
    ui::{
        icons::{Icon, icon},
        widgets::{DraggedTrack, empty_placeholder, playing_marker, thumbnail},
    },
};

impl MusicPlayer {
    pub(crate) fn render_queue(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.tracks.is_empty() {
            return empty_placeholder(
                "The queue is empty",
                "Play something, or drop audio files here.",
            );
        }

        let can_reorder = self.search_query.trim().is_empty();
        let visible_indices = self.visible_queue_indices();

        if visible_indices.is_empty() {
            return self.no_matches("songs in the queue");
        }

        let digits = self.tracks.len().max(1).ilog10() + 1;
        let num_width = (digits as f32 * 10.).max(28.);
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let row_count = visible_indices.len();
        let selected_count = self.selected_count();

        let show_album = self.table_overhang() == 0.;
        let list = uniform_list(
            "playlist",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|vis_ix| {
                        let ix = visible_indices[vis_ix];
                        let track = &this.tracks[ix];
                        let is_current = this.current == Some(ix);
                        let is_playing_now = is_current && this.is_playing();
                        if is_playing_now {
                            this.playing_bar_drawn.set(true);
                        }
                        let is_fav = this.library_store.favorites.contains(&track.path);
                        let fav_path = track.path.clone();
                        let row_key = RowKey::Queued(track.id);
                        let is_selected = this.selection.contains(&row_key);
                        let (key_1, key_2, key_3) =
                            (row_key.clone(), row_key.clone(), row_key.clone());
                        let drag_row = row_key.clone();
                        let drag_path = track.path.clone();
                        let menu_row = this.context_menu.as_ref().and_then(|m| match m.target {
                            ContextTarget::Queue(q) => Some(q),
                            ContextTarget::Library { .. }
                            | ContextTarget::Selected
                            | ContextTarget::SidebarPlaylist(_) => None,
                        });
                        let track_id = track.id;
                        let menu_here = menu_row == Some(track_id);
                        let up_next_pos = track.by_hand.then(|| ix.saturating_sub(1));
                        let being_dragged = this
                            .drag
                            .as_ref()
                            .filter(|_| can_reorder)
                            .is_some_and(|d| if d.many { is_selected } else { d.from == ix });
                        let indicator = this.drag.as_ref().filter(|_| can_reorder).and_then(|d| {
                            let (from, gap) = (d.from, d.gap?);
                            if !d.many && (gap == from || gap == from + 1) {
                                None
                            } else if gap == ix {
                                Some(true)
                            } else if gap == ix + 1 && ix + 1 == this.tracks.len() {
                                Some(false)
                            } else {
                                None
                            }
                        });
                        let marker = if is_playing_now {
                            Some(Icon::Play)
                        } else if is_current && this.active {
                            Some(Icon::Pause)
                        } else {
                            None
                        };
                        let lib_entry = this
                            .library_by_path
                            .get(&track.path)
                            .map(|&li| &this.library_tracks[li]);
                        let artist_key = lib_entry
                            .filter(|lt| lt.artist.is_some())
                            .map(library::artist_key_for);
                        let album_key = lib_entry
                            .filter(|lt| lt.album.is_some())
                            .map(library::album_key_for);
                        let album_label: SharedString =
                            track.album.clone().unwrap_or_else(|| UNKNOWN_ALBUM.into());
                        let has_real_album = track.album.is_some();
                        let artist: SharedString = match &track.artist {
                            Some(artist) => artist.clone(),
                            None if track.tags_loaded => UNKNOWN_ARTIST.into(),
                            None => "".into(),
                        };
                        let row_group: SharedString = format!("q-tr-{ix}").into();

                        div()
                            .id(ix)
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
                                        ContextTarget::Queue(track_id),
                                        ev.position,
                                        cx,
                                    );
                                    cx.stop_propagation();
                                }),
                            )
                            .child(
                                div()
                                    .id(("q-num-play", ix))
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
                                        } else {
                                            this.play_index(ix, cx);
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
                                                None => d.child(SharedString::from(format!(
                                                    "{}",
                                                    ix + 1
                                                ))),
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
                                            .id(("q-artist", ix))
                                            .self_start()
                                            .max_w_full()
                                            .truncate()
                                            .text_sm()
                                            .text_color(rgb(if track.artist.is_some() {
                                                MUTED
                                            } else {
                                                DIM
                                            }))
                                            .when_some(artist_key, |el, ark| {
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
                                                                NavView::ArtistDetail(ark.clone()),
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .child(artist),
                                    ),
                            )
                            .when_some(up_next_pos.filter(|_| !is_current), |d, pos| {
                                d.child(div().flex_none().text_sm().text_color(rgb(MUTED)).child(
                                    match pos {
                                        0 => "Up next".to_string(),
                                        n => format!("Up next, {}", n + 1),
                                    },
                                ))
                            })
                            .when(show_album, |d| {
                                d.child(
                                    div()
                                        .id(("q-album", ix))
                                        .w(px(scaled(ALBUM_WIDTH)))
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                                        .when_some(album_key, |el, ak| {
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
                                                            NavView::AlbumDetail(ak.clone()),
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
                                            .id(("fav-queue", ix))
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
                                            .id(("more-queue", ix))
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
                                                            ContextTarget::Queue(track_id),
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
                                if !this.click_selects(&row_key, ev, cx) {
                                    this.play_index(ix, cx);
                                }
                            }))
                            // ---- drag to reorder or drop onto sidebar playlist ----
                            .relative()
                            .when(being_dragged, |d| d.opacity(0.35))
                            .when_some(indicator, |d, at_top| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(12.))
                                        .right(px(scaled(12.)))
                                        .h(px(2.))
                                        .rounded(px(CORNER))
                                        .bg(rgb(palette().accent))
                                        .map(|l| {
                                            if at_top {
                                                l.top(px(-1.))
                                            } else {
                                                l.bottom(px(-1.))
                                            }
                                        }),
                                )
                            })
                            .on_drag(
                                DraggedTrack {
                                    row: drag_row,
                                    ix,
                                    path: drag_path,
                                    count: if is_selected { selected_count } else { 1 },
                                    reorderable: can_reorder,
                                    title: track.title.clone(),
                                    artist: track.artist.clone(),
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
        .track_scroll(&self.playlist_scroll)
        .flex_1()
        .on_drag_move(
            cx.listener(move |this, ev: &DragMoveEvent<DraggedTrack>, _, cx| {
                if !can_reorder || !ev.drag(cx).reorderable {
                    return;
                }
                let (from, many) = (ev.drag(cx).ix, ev.drag(cx).count > 1);
                let drag = this.drag.get_or_insert(PlaylistDrag {
                    from,
                    many,
                    gap: None,
                    pointer: ev.event.position,
                    list: ev.bounds,
                    last_frame: None,
                });
                drag.pointer = ev.event.position;
                drag.list = ev.bounds;
                this.context_menu = None;
                this.update_drop_gap();
                cx.notify();
            }),
        )
        .on_drop(cx.listener(move |this, dragged: &DraggedTrack, _, cx| {
            if can_reorder
                && dragged.reorderable
                && let Some(gap) = this.drag.take().and_then(|d| d.gap)
            {
                this.move_tracks(&this.dragged_rows(dragged), gap, cx);
            } else {
                this.drag = None;
            }
            cx.notify();
        }))
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.playlist_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(list.into_any_element(), ScrollTarget::Queue, cx)
    }
}
