//! The Queue view.

use gpui::{
    AnyElement, Context, DragMoveEvent, MouseButton, MouseDownEvent, Point, ScrollEvent,
    SharedString, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView, PlaylistDrag, ScrollTarget},
    },
    format::format_time,
    library::{self, UNKNOWN_ALBUM, UNKNOWN_ARTIST},
    settings::palette,
    theme::{BUTTON, DIM, MUTED, ROW_HOVER, TEXT, row_height, scaled, thumb_size},
    ui::{
        icons::{Icon, icon},
        widgets::{DraggedTrack, empty_placeholder, playing_marker, thumbnail},
    },
};

impl MusicPlayer {
    pub(crate) fn render_queue(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.tracks.is_empty() {
            return empty_placeholder(
                Icon::Queue,
                "Playback queue is empty",
                "Play any song, album or artist from your Library, or drop audio files here.",
            );
        }

        let query = self.search_query.trim().to_lowercase();
        let can_reorder = query.is_empty();
        let visible_indices: Vec<usize> = if can_reorder {
            (0..self.tracks.len()).collect()
        } else {
            let terms: Vec<&str> = query.split_whitespace().collect();
            self.tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    terms.iter().all(|term| {
                        t.title.to_lowercase().contains(term)
                            || t.artist
                                .as_ref()
                                .is_some_and(|a| a.to_lowercase().contains(term))
                            || t.album
                                .as_ref()
                                .is_some_and(|a| a.to_lowercase().contains(term))
                    })
                })
                .map(|(i, _)| i)
                .collect()
        };

        if visible_indices.is_empty() {
            return empty_placeholder(
                Icon::Search,
                "No matching tracks in queue",
                "Try a different filter term or clear the filter box.",
            );
        }

        let digits = self.tracks.len().max(1).ilog10() + 1;
        let num_width = (digits as f32 * 10.).max(28.);
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let row_count = visible_indices.len();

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
                        let is_fav = this.library_store.favorites.contains(&track.path);
                        let fav_path = track.path.clone();
                        let drag_path = track.path.clone();
                        let menu_row = this.context_menu.as_ref().and_then(|m| match m.target {
                            ContextTarget::Queue(q) => Some(q),
                            ContextTarget::Library { .. } | ContextTarget::SidebarPlaylist(_) => {
                                None
                            }
                        });
                        let menu_here = menu_row == Some(ix);
                        let up_next_pos = this.up_next_queue.iter().position(|&id| id == track.id);
                        let dragging_from =
                            this.drag.as_ref().filter(|_| can_reorder).map(|d| d.from);
                        let indicator = this.drag.as_ref().filter(|_| can_reorder).and_then(|d| {
                            let (from, gap) = (d.from, d.gap?);
                            if gap == from || gap == from + 1 {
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
                            .when(is_current, |d| d.bg(rgb(palette().row_active)))
                            .when(!is_current && menu_here, |d| d.bg(rgb(ROW_HOVER)))
                            .when(!is_current, |d| d.hover(|s| s.bg(rgb(ROW_HOVER))))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.open_context_menu(
                                        ContextTarget::Queue(ix),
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
                                    .h(px(32.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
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
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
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
                                    .min_w_0()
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
                                            .when(is_current, |d| {
                                                d.font_weight(gpui::FontWeight::SEMIBOLD)
                                            })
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
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        cx.stop_propagation();
                                                        this.navigate(
                                                            NavView::ArtistDetail(ark.clone()),
                                                            cx,
                                                        );
                                                    }))
                                            })
                                            .child(artist),
                                    ),
                            )
                            .when_some(up_next_pos.filter(|_| !is_current), |d, pos| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(rgb(palette().row_active))
                                        .text_xs()
                                        .text_color(rgb(palette().accent))
                                        .child(format!("Next #{}", pos + 1)),
                                )
                            })
                            .child(
                                div()
                                    .id(("q-album", ix))
                                    .w(px(210.))
                                    .flex_none()
                                    .truncate()
                                    .text_sm()
                                    .text_color(rgb(if has_real_album { MUTED } else { DIM }))
                                    .when_some(album_key, |el, ak| {
                                        el.hover(|s| s.text_color(rgb(TEXT)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                            }))
                                    })
                                    .child(album_label),
                            )
                            .child(
                                div()
                                    .w(px(64.))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_end()
                                    .gap_1()
                                    .child(
                                        div()
                                            .id(("fav-queue", ix))
                                            .size(px(30.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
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
                                            .size(px(30.))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_full()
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
                                                            ContextTarget::Queue(ix),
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
                            .on_click(cx.listener(move |this, _, _, cx| this.play_index(ix, cx)))
                            // ---- drag to reorder or drop onto sidebar playlist ----
                            .relative()
                            .when(dragging_from == Some(ix), |d| d.opacity(0.35))
                            .when_some(indicator, |d, at_top| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(12.))
                                        .right(px(12.))
                                        .h(px(2.))
                                        .rounded_full()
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
                                    ix,
                                    path: drag_path,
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
                let from = ev.drag(cx).ix;
                let drag = this.drag.get_or_insert(PlaylistDrag {
                    from,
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
                this.move_track(dragged.ix, gap, cx);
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
