//! One song in a list. Songs, Favorites, albums, artists, playlists and the
//! queue all use it.

use std::{path::PathBuf, rc::Rc, sync::Arc, time::Duration};

use gpui::{
    ClickEvent, Context, Div, DragMoveEvent, ElementId, MouseButton, MouseDownEvent, Point,
    SharedString, Stateful, canvas, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ContextTarget, NavView, PlaylistDrag},
    },
    format::format_time,
    library::{self, LibraryTrack, UNKNOWN_ALBUM, UNKNOWN_ARTIST},
    settings::palette,
    theme::{
        CORNER, DIM, MUTED, PLAYING_ALPHA, TEXT, TITLE_MIN_WIDTH, button_hover, row_height,
        row_hover, scaled, thumb_size, with_alpha,
    },
    ui::{
        icons::{Icon, icon},
        song_touch::TouchedSong,
        widgets::{DraggedTrack, accent_edge, playing_marker, thumbnail},
    },
};

type Play = Rc<dyn Fn(&mut MusicPlayer, &mut Context<MusicPlayer>)>;

pub(crate) struct SongRow {
    /// Its place in the list.
    pub(crate) ix: usize,
    pub(crate) key: RowKey,
    pub(crate) path: PathBuf,
    pub(crate) number: SharedString,
    pub(crate) number_width: f32,
    pub(crate) title: SharedString,
    pub(crate) artist: Credit,
    /// `None` leaves out the column.
    pub(crate) album: Option<Credit>,
    /// Shown beside the title.
    pub(crate) note: Option<String>,
    /// The note goes at the end of the row, where the length would be.
    pub(crate) note_last: bool,
    pub(crate) duration: Option<Duration>,
    pub(crate) thumb: Option<Arc<gpui::Image>>,
    pub(crate) is_current: bool,
    /// What its right-click menu is for.
    pub(crate) menu: ContextTarget,
    /// The length of the list, if its songs can be dragged to another place.
    pub(crate) reorder_in: Option<usize>,
    /// How many songs are selected in the whole list.
    pub(crate) selected_count: usize,
    /// Time for the playing marker, in seconds.
    pub(crate) anim_t: f32,
    /// Play the list from here.
    pub(crate) play: Play,
}

/// The artist or album of a song.
pub(crate) struct Credit {
    pub(crate) label: SharedString,
    /// Whether the song's tags name one.
    pub(crate) known: bool,
    /// What a click on it opens.
    pub(crate) page: Option<NavView>,
}

impl Credit {
    pub(crate) fn artist_of(track: &LibraryTrack) -> Self {
        let known = track.artist.is_some();
        Self {
            label: track
                .artist
                .clone()
                .unwrap_or_else(|| UNKNOWN_ARTIST.into()),
            known,
            page: known.then(|| NavView::ArtistDetail(library::artist_key_for(track))),
        }
    }

    pub(crate) fn album_of(track: &LibraryTrack) -> Self {
        let known = track.album.is_some();
        Self {
            label: track.album.clone().unwrap_or_else(|| UNKNOWN_ALBUM.into()),
            known,
            page: known.then(|| NavView::AlbumDetail(library::album_key_for(track))),
        }
    }

    pub(crate) fn unknown(label: &'static str) -> Self {
        Self {
            label: label.into(),
            known: false,
            page: None,
        }
    }
}

impl MusicPlayer {
    /// Whether the playing song's bars can be drawn over the window.
    pub(crate) fn bars_can_float(&self) -> bool {
        !self.full_view.open && !self.page_covered()
    }

    /// Something is open that could be in front of what's on the page, or the page
    /// is on its way in.
    pub(crate) fn page_covered(&self) -> bool {
        self.dialog_open()
            || self.show_settings
            || self.dialogs.leaving()
            || self.context_menu.is_some()
            || self.menu_sheet.is_some()
            || self.open_dropdown.is_some()
            || self.drag.is_some()
            || self.song_touch.lifted()
            || self.external_drag_over
            || self.page_change.is_some()
            || self.full_view.slide.is_some()
    }

    pub(crate) fn render_song_row(&self, row: SongRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let touched = cfg!(target_os = "android").then(|| TouchedSong {
            ix: row.ix,
            key: row.key.clone(),
            path: row.path.clone(),
            title: row.title.clone(),
            artist: row.artist.label.clone(),
            thumb: row.thumb.clone(),
            movable: row.reorder_in.is_some(),
        });
        let row = if self.compact_layout() {
            self.render_compact_song_row(row, cx)
        } else {
            self.render_wide_song_row(row, cx)
        };
        match touched {
            Some(song) => self.touchable_row(row, song, cx),
            None => row,
        }
    }

    fn render_wide_song_row(&self, row: SongRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette();
        let ix = row.ix;
        let is_current = row.is_current;
        let is_playing_now = is_current && self.is_playing();
        // The moving bars are drawn over the window, so only where nothing
        // could be in front of them.
        let bars_spot =
            (is_playing_now && self.bars_can_float()).then(|| self.playing_bars.clone());
        let is_fav = self.library_store.favorites.contains(&row.path);
        let is_selected = self.selection.contains(&row.key);
        let menu_here = self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.target == row.menu);
        let group: SharedString = format!("song-row-{ix}").into();

        let drag = self
            .drag
            .as_ref()
            .filter(|_| row.reorder_in.is_some() && !self.song_touch.lifted());
        let being_dragged = drag.is_some_and(|d| if d.many { is_selected } else { d.from == ix });
        // Where a dropped song would go: above this one, or below the last.
        let drop_line = drag.and_then(|d| {
            let (from, gap) = (d.from, d.gap?);
            if !d.many && (gap == from || gap == from + 1) {
                None
            } else if gap == ix {
                Some(true)
            } else if gap == ix + 1 && Some(gap) == row.reorder_in {
                Some(false)
            } else {
                None
            }
        });

        let number = div()
            .flex()
            .items_center()
            .justify_center()
            .group_hover(group.clone(), |s| s.opacity(0.))
            .map(|d| {
                if is_playing_now {
                    d.child(playing_marker(row.anim_t, p.accent, bars_spot.clone()))
                } else if is_current && self.active {
                    d.child(icon(Icon::Pause, 14., p.accent))
                } else {
                    d.child(row.number)
                }
            });
        let play_glyph = if is_playing_now {
            Icon::Pause
        } else {
            Icon::Play
        };
        let (key, play) = (row.key.clone(), row.play.clone());
        let play_button = div()
            .id("play")
            .relative()
            .w(px(row.number_width))
            .h(px(scaled(32.)))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(CORNER))
            .text_sm()
            .text_color(rgb(if is_current { p.accent } else { MUTED }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if this.click_selects(&key, ev, cx) {
                    return;
                }
                if is_current && this.active {
                    this.toggle_play(cx);
                } else {
                    play(this, cx);
                }
            }))
            .child(number)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.)
                    .group_hover(group.clone(), |s| s.opacity(1.))
                    .child(icon(
                        play_glyph,
                        15.,
                        if is_current { p.accent } else { TEXT },
                    )),
            );

        let drag_artist = row.artist.known.then(|| row.artist.label.clone());
        let names = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .truncate()
                    .text_color(rgb(if is_current { p.hover } else { TEXT }))
                    .child(row.title.clone()),
            )
            .child(
                credit("artist", row.artist, &row.key, cx)
                    .self_start()
                    .max_w_full(),
            );
        let album = row.album.map(|album| {
            credit("album", album, &row.key, cx)
                .w(px(self.album_column_width()))
                .min_w_0()
        });

        let heart = if is_fav {
            icon(Icon::HeartFilled, 16., p.accent)
        } else {
            icon(Icon::Heart, 16., MUTED)
        };
        let fav_path = row.path.clone();
        let heart_button = row_button("heart", is_fav, &group)
            .child(heart)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_favorite_path(&fav_path, cx);
            }));
        let (menu, menu_2) = (row.menu.clone(), row.menu);
        let more_button = row_button("more", menu_here, &group)
            .child(icon(Icon::More, 16., MUTED))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_context_menu(menu.clone(), ev.position, cx);
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation());

        let time = row.duration.map(format_time);
        let (note, last, last_width) = if row.note_last {
            (None, row.note, 116.)
        } else {
            (row.note, time, 54.)
        };

        let (key, play) = (row.key.clone(), row.play);
        div()
            .id(("song-row", ix))
            .group(group)
            .relative()
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .h(px(row_height()))
            .pl_3()
            .pr_7()
            .cursor_pointer()
            .when(is_current, |d| {
                d.bg(with_alpha(p.accent, PLAYING_ALPHA))
                    .child(accent_edge(scaled(36.)))
            })
            .when(!is_current && menu_here, |d| d.bg(row_hover()))
            .when(!is_current && !is_selected, |d| {
                d.hover(|s| s.bg(row_hover()))
            })
            .when(is_selected, |d| d.bg(rgb(p.tint)))
            .when(being_dragged, |d| d.opacity(0.35))
            .children(bars_spot.map(|spot| {
                canvas(
                    |_, _, _| {},
                    move |bounds, (), _, _| spot.borrow_mut().row = Some(bounds),
                )
                .absolute()
                .inset_0()
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.open_context_menu(menu_2.clone(), ev.position, cx);
                    cx.stop_propagation();
                }),
            )
            .child(play_button)
            .child(thumbnail(row.thumb.clone(), thumb_size()))
            .child(
                div()
                    .flex_1()
                    .min_w(px(scaled(TITLE_MIN_WIDTH)))
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(names)
                    .children(note.map(|note| {
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(note)
                    })),
            )
            .children(album)
            .child(
                div()
                    .w(px(scaled(64.)))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap_1()
                    .child(heart_button)
                    .child(more_button),
            )
            .child(
                div()
                    .w(px(scaled(last_width)))
                    .whitespace_nowrap()
                    .flex_none()
                    .text_right()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .children(last),
            )
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if !this.click_selects(&key, ev, cx) {
                    play(this, cx);
                }
            }))
            .children(drop_line.map(|above| {
                div()
                    .absolute()
                    .left(px(12.))
                    .right(px(scaled(12.)))
                    .h(px(2.))
                    .rounded(px(CORNER))
                    .bg(rgb(p.accent))
                    .map(|l| {
                        if above {
                            l.top(px(-1.))
                        } else {
                            l.bottom(px(-1.))
                        }
                    })
            }))
            .on_drag(
                DraggedTrack {
                    row: row.key,
                    ix,
                    path: row.path,
                    count: if is_selected { row.selected_count } else { 1 },
                    reorderable: row.reorder_in.is_some(),
                    title: row.title,
                    artist: drag_artist,
                    thumb: row.thumb,
                    grab: Point::default(),
                },
                |dragged, grab, _, cx| {
                    let mut card = dragged.clone();
                    card.grab = grab;
                    cx.new(|_| card)
                },
            )
    }

    /// Touch-friendly single-column song row for narrow mobile screens.
    fn render_compact_song_row(&self, row: SongRow, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = palette();
        let ix = row.ix;
        let is_current = row.is_current;
        let is_playing_now = is_current && self.is_playing();
        let bars_spot =
            (is_playing_now && self.bars_can_float()).then(|| self.playing_bars.clone());
        let is_fav = self.library_store.favorites.contains(&row.path);
        let is_selected = self.selection.contains(&row.key);
        let menu_here = self
            .context_menu
            .as_ref()
            .is_some_and(|m| m.target == row.menu);

        let subtitle = match (&row.note, row.note_last) {
            (Some(note), false) if !row.artist.label.is_empty() => {
                format!("{} \u{00b7} {note}", row.artist.label)
            }
            (Some(note), false) => note.clone(),
            _ => row.artist.label.to_string(),
        };
        let trailing = if row.note_last {
            row.note
        } else {
            row.duration.map(format_time)
        };

        let thumb = div()
            .relative()
            .flex_none()
            .child(thumbnail(row.thumb.clone(), thumb_size()))
            .when(is_current && self.active, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(CORNER))
                        .bg(with_alpha(0x000000, 0.55))
                        .flex()
                        .items_center()
                        .justify_center()
                        .map(|overlay| {
                            if is_playing_now {
                                overlay.child(playing_marker(row.anim_t, p.accent, bars_spot))
                            } else {
                                overlay.child(icon(Icon::Pause, 16., p.accent))
                            }
                        }),
                )
            });

        let (menu, menu_2) = (row.menu.clone(), row.menu);
        let more_button = div()
            .id(("song-more", ix))
            .size(px(scaled(38.)))
            .flex_none()
            .rounded(px(CORNER))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|s| s.bg(button_hover()))
            .child(icon(Icon::More, 20., MUTED))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_context_menu(menu.clone(), ev.position, cx);
                }),
            )
            .on_click(|_, _, cx| cx.stop_propagation());

        let play = row.play;
        div()
            .id(("song-row", ix))
            .relative()
            .flex()
            .items_center()
            .gap_2p5()
            .w_full()
            .h(px(row_height()))
            .pl_3()
            .pr_1p5()
            .cursor_pointer()
            .when(is_current, |d| {
                d.bg(with_alpha(p.accent, PLAYING_ALPHA))
                    // It would run into the color next to it.
                    .when(!self.song_touch.slid_right(&row.key), |d| {
                        d.child(accent_edge(scaled(36.)))
                    })
            })
            .when(!is_current && menu_here, |d| d.bg(row_hover()))
            .when(is_selected, |d| d.bg(rgb(p.tint)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.open_context_menu(menu_2.clone(), ev.position, cx);
                    cx.stop_propagation();
                }),
            )
            .child(thumb)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .truncate()
                            .text_base()
                            .when(is_current, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
                            .text_color(rgb(if is_current { p.hover } else { TEXT }))
                            .child(row.title),
                    )
                    .when(!subtitle.is_empty(), |d| {
                        d.child(
                            div()
                                .truncate()
                                .text_sm()
                                .text_color(rgb(if row.artist.known { MUTED } else { DIM }))
                                .child(subtitle),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(is_fav, |d| {
                        d.child(div().px_0p5().child(icon(Icon::HeartFilled, 15., p.accent)))
                    })
                    .children(trailing.map(|text| {
                        div()
                            .whitespace_nowrap()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(text)
                    }))
                    .child(more_button),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if is_current && this.active {
                    this.toggle_play(cx);
                } else {
                    play(this, cx);
                }
            }))
    }

    /// Songs are being dragged over the list they're from.
    pub(crate) fn drag_songs_over(
        &mut self,
        ev: &DragMoveEvent<DraggedTrack>,
        cx: &mut Context<Self>,
    ) {
        let (from, many) = (ev.drag(cx).ix, ev.drag(cx).count > 1);
        let drag = self.drag.get_or_insert(PlaylistDrag {
            from,
            many,
            gap: None,
            pointer: ev.event.position,
            list: ev.bounds,
            last_frame: None,
        });
        drag.pointer = ev.event.position;
        drag.list = ev.bounds;
        self.context_menu = None;
        cx.notify();
    }
}

/// An artist or album name, which opens its page when clicked.
fn credit(
    id: impl Into<ElementId>,
    credit: Credit,
    row: &RowKey,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = row.clone();
    div()
        .id(id)
        .truncate()
        .text_sm()
        .text_color(rgb(if credit.known { MUTED } else { DIM }))
        .when_some(credit.page, |d, page| {
            d.hover(|s| s.text_color(rgb(TEXT)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    if !this.click_selects(&key, ev, cx) {
                        this.navigate(page.clone(), cx);
                    }
                }))
        })
        .child(credit.label)
}

/// A button at the end of a row. Unless it's to `stay`, it only shows while the
/// pointer is over the row.
fn row_button(id: &'static str, stay: bool, group: &SharedString) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(scaled(30.)))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CORNER))
        .when(!stay, |d| {
            d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.))
        })
        .hover(|s| s.bg(button_hover()))
}
