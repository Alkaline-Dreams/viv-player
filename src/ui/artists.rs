//! The Artists grid and the page of one artist.

use gpui::{
    AnyElement, Context, Div, Hsla, ObjectFit, ScrollEvent, Stateful, Window, div, prelude::*, px,
    rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, ScrollTarget},
    },
    format::format_duration_long,
    library::{self, ArtistSummary},
    settings::palette,
    theme::{BG, BUTTON, DIM, MUTED, PANEL, ROW_HOVER, TEXT, TRACK_BG, scaled, with_alpha},
    ui::{
        decoded_images::art,
        icons::{Icon, icon},
        widgets::{empty_placeholder, thumbnail},
    },
};

/// Artist card width (unscaled).
const ARTIST_CARD_W: f32 = 300.;

fn render_artist_card(
    ix: usize,
    artist: &ArtistSummary,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = artist.key.clone();
    let tracks_count = artist.track_indices.len();
    let subtitle = format!(
        "{} {} · {} {}",
        artist.album_count,
        if artist.album_count == 1 {
            "album"
        } else {
            "albums"
        },
        tracks_count,
        if tracks_count == 1 { "song" } else { "songs" }
    );

    div()
        .id(("artist-card", ix))
        .w(px(scaled(ARTIST_CARD_W)))
        .p_3()
        .rounded_xl()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(Hsla::from(rgb(TRACK_BG)))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ROW_HOVER)))
        .flex()
        .items_center()
        .gap_3()
        .child(
            div()
                .size(px(scaled(68.)))
                .flex_none()
                .rounded_lg()
                .overflow_hidden()
                .map(|d| match artist.thumb.clone() {
                    Some(t) => {
                        d.child(art(t).size_full().rounded_lg().object_fit(ObjectFit::Cover))
                    }
                    None => d
                        .bg(rgb(TRACK_BG))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(Icon::Users, scaled(30.), DIM)),
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_0p5()
                .child(
                    div()
                        .truncate()
                        .text_sm()
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .child(artist.name.clone()),
                )
                .child(
                    div()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(subtitle),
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
            return empty_placeholder(
                Icon::Users,
                "No matching artists",
                "Try a different search term or clear the search box.",
            );
        }

        let card_w = scaled(ARTIST_CARD_W);
        let gap = scaled(16.);
        let pad_x = scaled(24.);
        let row_h = scaled(128.);
        let usable = (f32::from(window.viewport_size().width) - self.sidebar_width()).max(200.);
        let cols = (((usable - pad_x * 2. + gap) / (card_w + gap)).floor() as usize).max(1);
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
                            .pt(px(scaled(14.)))
                            .flex()
                            .items_start()
                            .gap(px(gap))
                            .children(
                                (start..end).map(|ix| render_artist_card(ix, &artists[ix], cx)),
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
            return empty_placeholder(Icon::Users, "Artist not found", "");
        };

        let filtered: Vec<usize> = artist
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        // Collect this artist's albums (sorted newest/chronological) so the
        // Artist page shows clickable Album chips right under the header.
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

        let count = artist.track_indices.len();
        let meta_line = format!(
            "{} {} · {} {} · {}",
            artist.album_count,
            if artist.album_count == 1 {
                "album"
            } else {
                "albums"
            },
            count,
            if count == 1 { "song" } else { "songs" },
            format_duration_long(artist.total_duration)
        );

        let play_all = artist.track_indices.clone();
        let queue_all = artist.track_indices.clone();

        let hero = div()
            .flex()
            .flex_col()
            .gap_3()
            .px_6()
            .py_4()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_5()
                    .child(
                        div()
                            .group("artist-hero-art")
                            .relative()
                            .size(px(scaled(132.)))
                            .flex_none()
                            .rounded_xl()
                            .overflow_hidden()
                            .shadow_md()
                            .map(|d| match artist.thumb {
                                Some(t) => d.child(
                                    art(t).size_full().rounded_xl().object_fit(ObjectFit::Cover),
                                ),
                                None => d
                                    .bg(rgb(TRACK_BG))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Users, 42., DIM)),
                            })
                            .child(
                                div()
                                    .id("artist-hero-play")
                                    .absolute()
                                    .bottom(px(scaled(8.)))
                                    .right(px(scaled(8.)))
                                    .size(px(scaled(40.)))
                                    .rounded_full()
                                    .bg(rgb(palette().accent))
                                    .hover(|s| s.bg(rgb(palette().hover)))
                                    .shadow_md()
                                    .cursor_pointer()
                                    .opacity(0.)
                                    .group_hover("artist-hero-art", |s| s.opacity(1.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Play, scaled(17.), 0xffffff))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.shuffle {
                                            this.shuffle_library_list(&play_all, cx);
                                        } else {
                                            this.play_library_list(&play_all, 0, cx);
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_2xl()
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .truncate()
                                    .child(artist.name),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(div().text_xs().text_color(rgb(MUTED)).child(meta_line))
                                    .child(
                                        div()
                                            .id("artist-enqueue")
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_full()
                                            .cursor_pointer()
                                            .text_xs()
                                            .text_color(rgb(MUTED))
                                            .hover(|s| s.bg(rgb(BUTTON)).text_color(rgb(TEXT)))
                                            .child(icon(Icon::Queue, 13., MUTED))
                                            .child("Add to queue")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.enqueue_library_indices(&queue_all, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .when(!artist_albums.is_empty(), |d| {
                d.child(
                    div()
                        .id("artist-albums-strip")
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .children(artist_albums.into_iter().take(12).enumerate().map(
                            |(i, alb)| {
                                let ak = alb.key.clone();
                                let sub = match alb.year {
                                    Some(y) => format!("{y} · {} songs", alb.track_indices.len()),
                                    None => format!("{} songs", alb.track_indices.len()),
                                };
                                div()
                                    .id(("artist-alb-chip", i))
                                    .flex()
                                    .items_center()
                                    .gap_2p5()
                                    .p_1p5()
                                    .pr_3()
                                    .max_w(px(230.))
                                    .rounded_lg()
                                    .bg(rgb(BG))
                                    .border_1()
                                    .border_color(with_alpha(TRACK_BG, 0.7))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(rgb(ROW_HOVER)))
                                    .child(thumbnail(alb.thumb.clone(), scaled(38.)))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_col()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .child(alb.title),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_xs()
                                                    .text_color(rgb(MUTED))
                                                    .child(sub),
                                            ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(NavView::AlbumDetail(ak.clone()), cx);
                                    }))
                            },
                        )),
                )
            });

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(self.render_library_track_list(filtered, false, false, None, cx))
            .into_any_element()
    }
}
