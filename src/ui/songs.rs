//! The Songs and Favorites views, and the track list that albums, artists and
//! the history share.

use std::{rc::Rc, sync::Arc, time::Duration};

use gpui::{
    AnyElement, Context, Div, MouseButton, MouseDownEvent, ScrollEvent, div, prelude::*, px, rgb,
    uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        selection::RowKey,
        state::{ContextTarget, HistoryList, NavView, ScrollTarget},
    },
    format::{format_ago, format_count},
    history,
    library::{LibraryTrack, SongSort},
    theme::{DIM, LINE_ALPHA, MUTED, TEXT, TITLE_MIN_WIDTH, scaled, thumb_size, with_alpha},
    ui::{
        icons::{Icon, icon},
        song_row::{Credit, SongRow},
        widgets::{TextTooltip, action_btn, empty_placeholder},
    },
};

/// Width of the column with the row numbers, in a list of `count` songs.
pub(crate) fn number_width(count: usize) -> f32 {
    let digits = count.max(1).ilog10() + 1;
    (digits as f32 * 10.).max(28.)
}

/// The song table a sort bar belongs to. Each keeps its own sorting.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum SongTable {
    /// Songs and Favorites.
    Library,
    Playlist(usize),
    Artist,
}

/// What a list sorted by plays says beside a song's title.
pub(crate) fn track_note(track: &LibraryTrack, sort: Option<SongSort>, now: i64) -> Option<String> {
    let plays = track.plays;
    match sort? {
        SongSort::Plays if plays.count > 0 => Some(format_count(plays.count as usize, "play")),
        SongSort::LastPlayed if plays.last > 0 => {
            let since = u64::try_from(now - plays.last).unwrap_or(0);
            Some(format_ago(Duration::from_millis(since)))
        }
        _ => None,
    }
}

/// Play, Shuffle and Queue for an album or artist.
pub(crate) fn play_buttons(songs: Arc<[usize]>, cx: &mut Context<MusicPlayer>) -> Div {
    let (to_play, to_shuffle, to_queue) = (songs.clone(), songs.clone(), songs);
    div()
        .child(
            action_btn("play-all", Some(Icon::Play), "Play", true).on_click(
                cx.listener(move |this, _, _, cx| this.play_library_list(&to_play, 0, cx)),
            ),
        )
        .child(
            action_btn("shuffle-all", Some(Icon::Shuffle), "Shuffle", false).on_click(
                cx.listener(move |this, _, _, cx| this.shuffle_library_list(&to_shuffle, cx)),
            ),
        )
        .child(
            action_btn("enqueue-all", Some(Icon::Queue), "Queue", false).on_click(
                cx.listener(move |this, _, _, cx| this.enqueue_library_indices(&to_queue, cx)),
            ),
        )
}

impl MusicPlayer {
    pub(crate) fn render_songs_view(
        &self,
        favorites_only: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let indices = self.cached_visible_song_arc();
        if indices.is_empty() {
            return if favorites_only && self.library_store.favorites.is_empty() {
                empty_placeholder(
                    "No favorites yet",
                    if cfg!(target_os = "android") {
                        "Tap the dots next to a song to add it."
                    } else {
                        "Click a song's heart, or press F while it plays."
                    },
                )
            } else {
                self.no_matches(if favorites_only { "favorites" } else { "songs" })
            };
        }

        let sort_bar = self.render_sort_header(indices.len(), SongTable::Library, cx);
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

    /// The column names over a song table; click one to sort by it.
    pub(crate) fn render_sort_header(
        &self,
        count: usize,
        table: SongTable,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.compact_layout() {
            return self.render_compact_sort_header(count, table, cx);
        }
        let s = &self.settings;
        let (current_sort, asc) = match table {
            SongTable::Library => (Some(s.song_sort), s.song_sort_asc),
            SongTable::Playlist(ix) => match self.library_store.playlists.get(ix) {
                Some(pl) => (pl.sort, !pl.sort_descending),
                None => (None, true),
            },
            SongTable::Artist => (s.artist_sort, s.artist_sort_asc),
        };
        // What clicking the "#" goes back to.
        let own_order = match table {
            SongTable::Library => None,
            SongTable::Playlist(_) => Some("Playlist order"),
            SongTable::Artist => Some("Album order"),
        };

        let col_btn =
            |id: &'static str, label: &'static str, sort: SongSort, cx: &mut Context<Self>| {
                let active = current_sort == Some(sort);
                let arrow = if asc { Icon::ArrowUp } else { Icon::ArrowDown };
                div()
                    .id(id)
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(if active { TEXT } else { MUTED }))
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .child(label)
                    .when(active, |d| d.child(icon(arrow, 13., TEXT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.table_slide.dragged {
                            return;
                        }
                        match table {
                            SongTable::Library => this.set_song_sort(sort, cx),
                            SongTable::Playlist(ix) => this.sort_playlist(ix, Some(sort), cx),
                            SongTable::Artist => this.set_artist_sort(Some(sort), cx),
                        }
                    }))
            };

        let number = div()
            .id("sort-number")
            .w(px(number_width(count)))
            .flex_none()
            .text_center()
            .text_xs()
            .text_color(rgb(if current_sort.is_none() { TEXT } else { DIM }))
            .child("#")
            .when_some(own_order, |d, name| {
                d.cursor_pointer()
                    .hover(|s| s.text_color(rgb(TEXT)))
                    .tooltip(move |_, cx| cx.new(|_| TextTooltip(name.into())).into())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.table_slide.dragged {
                            return;
                        }
                        match table {
                            SongTable::Library => {}
                            SongTable::Playlist(ix) => this.sort_playlist(ix, None, cx),
                            SongTable::Artist => this.set_artist_sort(None, cx),
                        }
                    }))
            });

        let columns = div()
            .flex_none()
            .w(px(self.table_width()))
            .ml(px(-self.table_slide.offset))
            .h_full()
            .flex()
            .items_center()
            .gap_3()
            .pl_3()
            .pr_7()
            .child(number)
            .child(div().w(px(thumb_size())).flex_none())
            .child(
                div()
                    .flex_1()
                    .min_w(px(scaled(TITLE_MIN_WIDTH)))
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(col_btn("sort-title", "Title", SongSort::Title, cx))
                    // Every song on an artist's page is by the same one.
                    .when(table != SongTable::Artist, |d| {
                        d.child(col_btn("sort-artist", "Artist", SongSort::Artist, cx))
                    })
                    .when(s.play_history, |d| {
                        d.child(col_btn("sort-plays", "Plays", SongSort::Plays, cx))
                            .when(!matches!(table, SongTable::Playlist(_)), |d| {
                                d.child(col_btn("sort-played", "Played", SongSort::LastPlayed, cx))
                            })
                    }),
            )
            .child(
                div()
                    .w(px(self.album_column_width()))
                    .min_w_0()
                    .flex()
                    .child(col_btn("sort-album", "Album", SongSort::Album, cx)),
            )
            .child(div().w(px(scaled(64.))).flex_none())
            .child(
                div()
                    .w(px(scaled(54.)))
                    .whitespace_nowrap()
                    .flex_none()
                    .flex()
                    .justify_end()
                    .child(col_btn("sort-duration", "Time", SongSort::Duration, cx)),
            );

        // A line under the part in view, when there's more to the side.
        let (page, table) = (self.page_width(), self.table_width());
        let in_view = (self.table_overhang() > 0.).then(|| {
            div()
                .absolute()
                .bottom_0()
                .left(px(self.table_slide.offset * page / table))
                .w(px(page * page / table))
                .h(px(3.))
                .bg(with_alpha(TEXT, 0.25))
        });

        div()
            .id("sort-bar")
            .relative()
            .flex_none()
            .flex()
            .h(px(scaled(36.)))
            .overflow_hidden()
            .border_b_1()
            .border_color(with_alpha(0xffffff, LINE_ALPHA))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| this.grab_table(ev.position, cx)),
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta = ev.delta.pixel_delta(px(20.));
                let by = f32::from(if delta.x == px(0.) { delta.y } else { delta.x });
                this.slide_table_to(this.table_slide.offset - by, cx);
            }))
            .child(columns)
            .children(in_view)
            .into_any_element()
    }

    /// Compact mobile sort + quick Play/Shuffle bar over song lists.
    fn render_compact_sort_header(
        &self,
        count: usize,
        table: SongTable,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = &self.settings;
        let (current_sort, asc) = match table {
            SongTable::Library => (Some(s.song_sort), s.song_sort_asc),
            SongTable::Playlist(ix) => match self.library_store.playlists.get(ix) {
                Some(pl) => (pl.sort, !pl.sort_descending),
                None => (None, true),
            },
            SongTable::Artist => (s.artist_sort, s.artist_sort_asc),
        };
        let mut choices: Vec<Option<SongSort>> = match table {
            SongTable::Library => vec![
                Some(SongSort::Title),
                Some(SongSort::Artist),
                Some(SongSort::Album),
                Some(SongSort::Duration),
            ],
            SongTable::Playlist(_) => vec![
                None,
                Some(SongSort::Title),
                Some(SongSort::Artist),
                Some(SongSort::Album),
                Some(SongSort::Duration),
            ],
            SongTable::Artist => vec![
                None,
                Some(SongSort::Title),
                Some(SongSort::Album),
                Some(SongSort::Duration),
            ],
        };
        if s.play_history {
            choices.push(Some(SongSort::Plays));
            if !matches!(table, SongTable::Playlist(_)) {
                choices.push(Some(SongSort::LastPlayed));
            }
        }
        let next_sort = choices
            .iter()
            .position(|&c| c == current_sort)
            .map(|i| choices[(i + 1) % choices.len()])
            .unwrap_or(choices[0]);

        let sort_name = match current_sort {
            None => match table {
                SongTable::Playlist(_) => "Playlist order",
                SongTable::Artist => "Album order",
                SongTable::Library => "Title",
            },
            Some(SongSort::Title) => "Title",
            Some(SongSort::Artist) => "Artist",
            Some(SongSort::Album) => "Album",
            Some(SongSort::Duration) => "Time",
            Some(SongSort::Plays) => "Plays",
            Some(SongSort::LastPlayed) => "Played",
        };
        let favorites_view = self.nav == NavView::Favorites;
        let arrow = if asc { Icon::ArrowUp } else { Icon::ArrowDown };

        div()
            .id("compact-sort-bar")
            .flex_none()
            .h(px(44.))
            .px_3()
            .border_b_1()
            .border_color(with_alpha(0xffffff, LINE_ALPHA))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                // Plain words, like the columns' names on a computer.
                div()
                    .h_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .text_sm()
                    .text_color(rgb(MUTED))
                    .child(
                        div()
                            .id("compact-sort-cycle")
                            .h_full()
                            .min_w_0()
                            .pr_1()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .active(|s| s.text_color(rgb(TEXT)))
                            .child(icon(Icon::Sort, 16., MUTED))
                            .child(div().truncate().child(sort_name))
                            .on_click(cx.listener(move |this, _, _, cx| match table {
                                SongTable::Library => {
                                    if let Some(sort) = next_sort {
                                        this.set_song_sort(sort, cx);
                                    }
                                }
                                SongTable::Playlist(ix) => this.sort_playlist(ix, next_sort, cx),
                                SongTable::Artist => this.set_artist_sort(next_sort, cx),
                            })),
                    )
                    .when_some(current_sort, |d, sort| {
                        d.child(
                            // Wider than it looks, for a finger.
                            div()
                                .id("compact-sort-dir")
                                .h_full()
                                .flex_none()
                                .w(px(40.))
                                .pl_1()
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .child(icon(arrow, 15., MUTED))
                                .on_click(cx.listener(move |this, _, _, cx| match table {
                                    SongTable::Library => this.set_song_sort(sort, cx),
                                    SongTable::Playlist(ix) => {
                                        this.sort_playlist(ix, Some(sort), cx);
                                    }
                                    SongTable::Artist => this.set_artist_sort(Some(sort), cx),
                                })),
                        )
                    }),
            )
            .when(table == SongTable::Library && count > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            action_btn("compact-play-all", Some(Icon::Play), "Play", true)
                                .h(px(30.))
                                .px_2p5()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let songs = this.cached_visible_song_arc();
                                    if favorites_view {
                                        this.play_favorites_list(&songs, 0, false, cx);
                                    } else {
                                        this.play_library_list(&songs, 0, cx);
                                    }
                                })),
                        )
                        .child(
                            action_btn(
                                "compact-shuffle-all",
                                Some(Icon::Shuffle),
                                "Shuffle",
                                false,
                            )
                            .h(px(30.))
                            .px_2p5()
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let songs = this.cached_visible_song_arc();
                                    if favorites_view {
                                        this.play_favorites_list(&songs, 0, true, cx);
                                    } else {
                                        this.shuffle_library_list(&songs, cx);
                                    }
                                },
                            )),
                        ),
                )
            })
            .into_any_element()
    }

    /// A song list that slides sideways along with the sort bar above it.
    pub(crate) fn sliding_table(&self, list: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        if self.compact_layout() {
            return div()
                .id("sliding-table")
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(list)
                .into_any_element();
        }
        div()
            .id("sliding-table")
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .flex()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let by = f32::from(ev.delta.pixel_delta(px(20.)).x);
                if by != 0. {
                    this.slide_table_to(this.table_slide.offset - by, cx);
                }
            }))
            .child(
                div()
                    .flex_none()
                    .w(px(self.table_width()))
                    .ml(px(-self.table_slide.offset))
                    .flex()
                    .flex_col()
                    .child(list),
            )
            .into_any_element()
    }

    /// Virtualized track list used by Songs, Favorites, Album Detail, and Artist Detail.
    /// A `header` scrolls along with it.
    pub(crate) fn render_library_track_list(
        &self,
        indices: std::sync::Arc<[usize]>,
        use_album_track_numbers: bool,
        favorites_source: bool,
        header: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let count = indices.len();
        let multi_disc = use_album_track_numbers && {
            let mut discs = std::collections::BTreeSet::new();
            for &ix in indices.iter() {
                discs.insert(self.library_tracks[ix].disc_number.unwrap_or(1));
            }
            discs.len() > 1
        };
        let num_width = if multi_disc { 44. } else { number_width(count) };
        let compact = self.compact_layout();
        let slides = !compact
            && matches!(
                self.nav,
                NavView::Songs | NavView::Favorites | NavView::ArtistDetail(_)
            );
        let show_album =
            !compact && !use_album_track_numbers && (slides || self.table_overhang() == 0.);
        let anim_t = self.anim_origin.elapsed().as_secs_f32();
        let playing_path = self.playing_track_path();
        let selected_count = self.selected_count();
        let note = match self.nav {
            NavView::History(HistoryList::MostPlayed) => Some(SongSort::Plays),
            NavView::History(_) => Some(SongSort::LastPlayed),
            NavView::Songs | NavView::Favorites => Some(self.settings.song_sort),
            NavView::ArtistDetail(_) => self.settings.artist_sort,
            _ => None,
        };
        let note_last = matches!(self.nav, NavView::History(_));
        let now = history::now_ms();

        let list = uniform_list(
            "library-tracks",
            count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                range
                    .map(|ix| {
                        let track = &this.library_tracks[indices[ix]];
                        let number = if use_album_track_numbers {
                            let number = track.track_number.unwrap_or((ix + 1) as u32);
                            if multi_disc {
                                format!("{}-{number:02}", track.disc_number.unwrap_or(1))
                            } else {
                                number.to_string()
                            }
                        } else {
                            (ix + 1).to_string()
                        };
                        let artist = Credit {
                            label: if track.tags_loaded {
                                track.display_artist().to_string().into()
                            } else {
                                "".into()
                            },
                            ..Credit::artist_of(track)
                        };
                        let songs = indices.clone();
                        let row = SongRow {
                            ix,
                            key: RowKey::Song(track.path.clone()),
                            path: track.path.clone(),
                            number: number.into(),
                            number_width: num_width,
                            title: track.title.clone(),
                            artist,
                            album: show_album.then(|| Credit::album_of(track)),
                            note: track_note(track, note, now),
                            note_last,
                            duration: track.duration,
                            thumb: track.thumb.clone(),
                            is_current: playing_path.as_ref() == Some(&track.path),
                            menu: ContextTarget::Library {
                                path: track.path.clone(),
                                playlist_row: None,
                            },
                            reorder_in: None,
                            selected_count,
                            anim_t,
                            play: Rc::new(move |this, cx| {
                                if favorites_source {
                                    this.play_favorites_list(&songs, ix, false, cx);
                                } else {
                                    this.play_library_list(&songs, ix, cx);
                                }
                            }),
                        };
                        this.render_song_row(row, cx)
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.library_scroll)
        .flex_1()
        // Shift and the wheel slide the table instead.
        .map(|mut list| {
            list.style().restrict_scroll_to_axis = Some(true);
            list
        })
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.close_context_menu(cx);
            this.library_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        if let Some(header) = header {
            return self.with_header(header, list);
        }
        let list = if slides {
            self.sliding_table(list.into_any_element(), cx)
        } else {
            list.into_any_element()
        };
        self.with_scrollbar(list, ScrollTarget::Library, cx)
    }
}
