//! The Artists grid and the page of one artist.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, ScrollEvent, Stateful, Window, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, ScrollTarget},
    },
    format::{format_count, format_duration_long},
    library::{self, ArtistSummary},
    theme::{CORNER, MUTED, ROW_HOVER, scaled},
    ui::{
        albums::{cover_tile, grid_columns, page_header},
        icons::Icon,
        widgets::{action_btn, empty_placeholder, text_btn, thumbnail},
    },
};

/// Narrowest an artist gets before a column is dropped (unscaled).
const MIN_ARTIST_W: f32 = 280.;

fn render_artist(
    ix: usize,
    artist: &ArtistSummary,
    width: f32,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = artist.key.clone();
    div()
        .id(("artist", ix))
        .w(px(width))
        .flex_none()
        .p_2()
        .rounded(px(CORNER))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ROW_HOVER)))
        .flex()
        .items_center()
        .gap_3()
        .child(cover_tile(artist.thumb.clone(), scaled(72.), Icon::Users))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().child(artist.name.clone()))
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!(
                            "{}, {}",
                            format_count(artist.album_count, "album"),
                            format_count(artist.track_indices.len(), "song"),
                        )),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::ArtistDetail(key.clone()), cx);
        }))
}

impl MusicPlayer {
    pub(crate) fn render_artists_grid(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let total = self.view_cache.visible_artists().len();
        if total == 0 {
            return self.no_matches("artists");
        }

        let gap = scaled(8.);
        let pad_x = scaled(16.);
        let usable =
            (f32::from(window.viewport_size().width) - self.sidebar_width() - pad_x * 2.).max(200.);
        let (cols, width) = grid_columns(usable, scaled(MIN_ARTIST_W), gap);
        let row_h = scaled(100.);
        let row_count = total.div_ceil(cols);

        let grid = uniform_list(
            "artists-grid",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let artists = this.view_cache.visible_artists();
                range
                    .map(|row| {
                        let start = row * cols;
                        let end = (start + cols).min(artists.len());
                        div()
                            .id(("artist-row", row))
                            .w_full()
                            .h(px(row_h))
                            .px(px(pad_x))
                            .flex()
                            .items_center()
                            .gap(px(gap))
                            .children(
                                (start..end).map(|ix| render_artist(ix, &artists[ix], width, cx)),
                            )
                    })
                    .collect()
            }),
        )
        .track_scroll(&self.grid_scroll)
        .flex_1()
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.grid_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));
        self.with_scrollbar(grid.into_any_element(), ScrollTarget::Grid, cx)
    }

    pub(crate) fn render_artist_detail(&self, key: String, cx: &mut Context<Self>) -> AnyElement {
        let Some(artist) = self
            .view_cache
            .all_artists
            .iter()
            .find(|a| a.key == key)
            .cloned()
        else {
            return empty_placeholder("That artist isn't in your library any more", "");
        };

        let filtered: Vec<usize> = artist
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        // This artist's albums, oldest first, shown under the header.
        let mut artist_albums: Vec<library::AlbumSummary> =
            library::group_albums(&self.library_tracks, "")
                .into_iter()
                .filter(|alb| {
                    alb.artist.to_lowercase() == key
                        || alb
                            .track_indices
                            .iter()
                            .any(|&ix| library::artist_key_for(&self.library_tracks[ix]) == key)
                })
                .collect();
        artist_albums.sort_by(|a, b| a.year.cmp(&b.year).then_with(|| a.title.cmp(&b.title)));

        let facts = div().text_sm().text_color(rgb(MUTED)).child(format!(
            "{}, {}, {}",
            format_count(artist.album_count, "album"),
            format_count(artist.track_indices.len(), "song"),
            format_duration_long(artist.total_duration)
        ));

        let songs = Arc::new(artist.track_indices);
        let (to_play, to_shuffle, to_queue) = (songs.clone(), songs.clone(), songs);
        let buttons = div()
            .child(
                action_btn("artist-play", Some(Icon::Play), "Play", true).on_click(
                    cx.listener(move |this, _, _, cx| this.play_library_list(&to_play, 0, cx)),
                ),
            )
            .child(
                action_btn("artist-shuffle", Some(Icon::Shuffle), "Shuffle", false).on_click(
                    cx.listener(move |this, _, _, cx| this.shuffle_library_list(&to_shuffle, cx)),
                ),
            )
            .child(text_btn("artist-enqueue", "Add to queue").on_click(
                cx.listener(move |this, _, _, cx| this.enqueue_library_indices(&to_queue, cx)),
            ));

        let albums = div()
            .id("artist-albums-strip")
            .px_4()
            .pb_3()
            .flex()
            .flex_wrap()
            .children(
                artist_albums
                    .into_iter()
                    .take(12)
                    .enumerate()
                    .map(|(i, alb)| {
                        let ak = alb.key.clone();
                        div()
                            .id(("artist-album", i))
                            .flex()
                            .items_center()
                            .gap_2p5()
                            .w(px(scaled(224.)))
                            .p_2()
                            .rounded(px(CORNER))
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(ROW_HOVER)))
                            .child(thumbnail(alb.thumb.clone(), scaled(44.)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .child(div().truncate().child(alb.title))
                                    .children(alb.year.map(|y| {
                                        div().text_color(rgb(MUTED)).child(y.to_string())
                                    })),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                            }))
                    }),
            );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(page_header(
                cover_tile(artist.thumb, scaled(148.), Icon::Users),
                artist.name,
                facts,
                buttons,
            ))
            .child(albums)
            .child(self.render_library_track_list(filtered, false, false, None, cx))
            .into_any_element()
    }
}
