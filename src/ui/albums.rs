//! The Albums grid and the page of one album.

use gpui::{
    AnyElement, Context, Div, Hsla, MouseButton, ObjectFit, ScrollEvent, Stateful, Window, div,
    prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, ScrollTarget},
    },
    format::format_duration_long,
    library::{self, AlbumKey, AlbumSummary, UNKNOWN_ARTIST},
    settings::palette,
    theme::{BUTTON, DIM, MUTED, PANEL, ROW_HOVER, TEXT, TRACK_BG, scaled, with_alpha},
    ui::{
        decoded_images::art,
        icons::{Icon, icon},
        widgets::empty_placeholder,
    },
};

/// Album grid cover art and card padding.
const ALBUM_COVER: f32 = 196.;

const ALBUM_CARD_PAD: f32 = 12.;

/// Album card width at the current UI scale: cover, padding and border.
fn album_card_w() -> f32 {
    scaled(ALBUM_COVER) + 2. * scaled(ALBUM_CARD_PAD) + 2.
}

fn render_album_card(
    ix: usize,
    album: &AlbumSummary,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = album.key.clone();
    let play_indices = album.track_indices.clone();
    let subtitle = match album.year {
        Some(y) => format!("{} · {y}", album.artist),
        None => album.artist.to_string(),
    };

    let cover = div()
        .relative()
        .size(px(scaled(ALBUM_COVER)))
        .rounded_lg()
        .overflow_hidden()
        .map(|d| match album.thumb.clone() {
            Some(t) => d.child(art(t).size_full().rounded_lg().object_fit(ObjectFit::Cover)),
            None => d
                .bg(rgb(TRACK_BG))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Disc, scaled(56.), DIM)),
        })
        .child(
            div()
                .id(("album-quick-play", ix))
                .absolute()
                .bottom(px(scaled(8.)))
                .right(px(scaled(8.)))
                .size(px(scaled(42.)))
                .rounded_full()
                .bg(rgb(palette().accent))
                .hover(|s| s.bg(rgb(palette().hover)))
                .shadow_md()
                .flex()
                .items_center()
                .justify_center()
                .child(icon(Icon::Play, scaled(18.), 0xffffff))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.play_library_list(&play_indices, 0, cx);
                })),
        );

    div()
        .id(("album-card", ix))
        .w(px(album_card_w()))
        .flex_none()
        .p(px(scaled(ALBUM_CARD_PAD)))
        .rounded_xl()
        .bg(rgb(PANEL))
        .border_1()
        .border_color(with_alpha(TRACK_BG, 0.7))
        .cursor_pointer()
        .hover(|s| s.bg(rgb(ROW_HOVER)))
        .flex()
        .flex_col()
        .gap_1p5()
        .child(cover)
        .child(
            div()
                .truncate()
                .text_sm()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(album.title.clone()),
        )
        .child(
            div()
                .truncate()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(subtitle),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::AlbumDetail(key.clone()), cx);
        }))
}

impl MusicPlayer {
    pub(crate) fn render_albums_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let total = self.view_cache.visible_albums().len();
        if total == 0 {
            return empty_placeholder(
                Icon::Disc,
                "No matching albums",
                "Try a different search term or clear the search box.",
            );
        }

        let card_w = album_card_w();
        let gap = scaled(18.);
        let pad_x = scaled(24.);
        let row_h = scaled(ALBUM_COVER + 132.);
        let usable = (f32::from(window.viewport_size().width) - self.sidebar_width()).max(200.);
        let cols = (((usable - pad_x * 2. + gap) / (card_w + gap)).floor() as usize).max(1);
        let row_count = total.div_ceil(cols);

        let grid = uniform_list(
            "albums-grid",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let albums = this.view_cache.visible_albums();
                range
                    .map(|row| {
                        let start = row * cols;
                        let end = (start + cols).min(albums.len());
                        div()
                            .id(("album-row", row))
                            .w_full()
                            .h(px(row_h))
                            .px(px(pad_x))
                            .pt(px(scaled(16.)))
                            .flex()
                            .items_start()
                            .gap(px(gap))
                            .children((start..end).map(|ix| render_album_card(ix, &albums[ix], cx)))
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

    pub(crate) fn render_album_detail(&self, key: AlbumKey, cx: &mut Context<Self>) -> AnyElement {
        let Some(album) = self
            .view_cache
            .all_albums
            .iter()
            .find(|a| a.key == key)
            .cloned()
        else {
            return empty_placeholder(Icon::Disc, "Album not found", "");
        };

        let filtered: Vec<usize> = album
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        let artist_key = album.artist.to_lowercase();
        let has_real_artist = album.artist.as_ref() != UNKNOWN_ARTIST;
        let meta_line = {
            let mut parts = Vec::new();
            if let Some(y) = album.year {
                parts.push(format!("{y}"));
            }
            let count = album.track_indices.len();
            parts.push(format!(
                "{count} {}",
                if count == 1 { "song" } else { "songs" }
            ));
            if !album.total_duration.is_zero() {
                parts.push(format_duration_long(album.total_duration));
            }
            parts.join(" · ")
        };

        let play_all = album.track_indices.clone();
        let queue_all = album.track_indices.clone();
        let cover_key = key.clone();

        let hero = div()
            .flex()
            .items_end()
            .gap_5()
            .px_6()
            .py_4()
            .bg(rgb(PANEL))
            .border_b_1()
            .border_color(Hsla::from(rgb(TRACK_BG)))
            .child(
                div()
                    .group("album-hero-art")
                    .relative()
                    .size(px(scaled(156.)))
                    .flex_none()
                    .rounded_xl()
                    .overflow_hidden()
                    .shadow_md()
                    .map(|d| match album.thumb {
                        Some(t) => {
                            d.child(art(t).size_full().rounded_xl().object_fit(ObjectFit::Cover))
                        }
                        None => d
                            .bg(rgb(TRACK_BG))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Disc, 48., DIM)),
                    })
                    .child(
                        div()
                            .id("album-hero-play")
                            .absolute()
                            .bottom(px(scaled(8.)))
                            .right(px(scaled(8.)))
                            .size(px(scaled(42.)))
                            .rounded_full()
                            .bg(rgb(palette().accent))
                            .hover(|s| s.bg(rgb(palette().hover)))
                            .shadow_md()
                            .cursor_pointer()
                            .opacity(0.)
                            .group_hover("album-hero-art", |s| s.opacity(1.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Play, scaled(18.), 0xffffff))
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
                            .child(album.title),
                    )
                    .child(
                        div()
                            .id("album-hero-artist")
                            .self_start()
                            .max_w_full()
                            .text_sm()
                            .text_color(rgb(palette().accent))
                            .truncate()
                            .when(has_real_artist, |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.text_color(rgb(palette().hover)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(
                                            NavView::ArtistDetail(artist_key.clone()),
                                            cx,
                                        );
                                    }))
                            })
                            .child(album.artist),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().text_xs().text_color(rgb(MUTED)).child(meta_line))
                            .child(
                                div()
                                    .id("album-enqueue")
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
                            )
                            .child(
                                div()
                                    .id("album-cover-edit")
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
                                    .child(icon(Icon::Edit, 13., MUTED))
                                    .child("Change cover")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_album_cover_editor(&cover_key, cx);
                                    })),
                            ),
                    ),
            );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(hero)
            .child(self.render_library_track_list(filtered, true, false, None, cx))
            .into_any_element()
    }
}
