//! The Albums grid and the page of one album.

use std::sync::Arc;

use gpui::{
    AnyElement, BoxShadow, Context, Div, MouseButton, ObjectFit, ScrollEvent, SharedString,
    Stateful, Window, div, prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, ScrollTarget},
    },
    format::{format_count, format_duration_long},
    library::{self, AlbumKey, AlbumSummary, UNKNOWN_ARTIST},
    settings::palette,
    theme::{CORNER, DIM, MUTED, PANEL, TEXT, TRACK_BG, scaled, ui_scale, with_alpha},
    ui::{
        decoded_images::art_at,
        icons::{Icon, icon},
        player_bar::PLAYER_BAR_HEIGHT,
        songs::play_buttons,
        topbar::TOPBAR_HEIGHT,
        widgets::{TextTooltip, empty_placeholder},
    },
};

/// Narrowest a cover in the grid gets before a column is dropped.
const MIN_COVER: f32 = 180.;
/// Most covers or pictures a grid has side by side. More room makes them larger.
const MAX_COLUMNS: f32 = 9.;

/// Narrowest a card gets in a grid `usable` wide: `min_w`, or more in a wide one.
pub(super) fn card_min_width(usable: f32, min_w: f32, gap: f32) -> f32 {
    scaled(min_w).max((usable + gap) / MAX_COLUMNS - gap)
}

/// What a page keeps for its songs, and the names of their columns, when there
/// are covers above them.
const SONGS_ROOM: f32 = 254.;
/// Space above and below the cover at the top of a page.
pub(super) const HEADER_PADDING: f32 = 50.;
/// Cover at the top of an album's page (square, logical px).
pub(super) const ALBUM_HERO_ART: f32 = 176.;
/// Smallest the cover at the top of a page gets: as tall as what's beside it.
const MIN_HEADER_COVER: f32 = 104.;

/// How many columns of at least `min_w` fit in `usable`, and how wide each is
/// when they share the space evenly.
pub(super) fn grid_columns(usable: f32, min_w: f32, gap: f32) -> (usize, f32) {
    let cols = (((usable + gap) / (min_w + gap)).floor() as usize).max(1);
    let width = (usable - gap * (cols - 1) as f32) / cols as f32;
    (cols, width.floor())
}

/// A square cover, or `missing` on grey when there is none.
pub(super) fn cover_tile(thumb: Option<Arc<gpui::Image>>, size: f32, missing: Icon) -> Div {
    let tile = div()
        .relative()
        .size(px(size))
        .flex_none()
        .rounded(px(CORNER))
        .overflow_hidden();
    match thumb {
        Some(t) => tile.child(
            art_at(t, size)
                .size_full()
                .rounded(px(CORNER))
                .object_fit(ObjectFit::Cover),
        ),
        None => tile
            .bg(rgb(TRACK_BG))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(missing, (size * 0.28).round(), DIM)),
    }
}

/// The pencil on a picture that can be changed, which shows while the mouse is
/// over `group`. While the picture is being changed it's a cross, and stays.
pub(super) fn edit_badge(group: &'static str, open: bool) -> Div {
    div()
        .absolute()
        .bottom(px(scaled(10.)))
        .right(px(scaled(10.)))
        .size(px(scaled(40.)))
        .rounded(px(CORNER))
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(PANEL))
        .opacity(if open { 1. } else { 0. })
        .group_hover(group, |s| s.opacity(1.))
        .child(icon(if open { Icon::Close } else { Icon::Edit }, 18., TEXT))
}

/// Behind a cover of `side` pixels that's not in a list: at the top of a page,
/// or the playing song's.
pub(super) fn cover_shadow(side: f32) -> Vec<BoxShadow> {
    // Small covers aren't as far off the page.
    let size = (side / ALBUM_HERO_ART).clamp(0.4, 1.4);
    let shadow = |down: f32, blur: f32, alpha: f32| {
        BoxShadow::new(px(0.), px(down * size), with_alpha(0x000000, alpha))
            .blur_radius(px(blur * size))
    };
    // A wide one for depth and a tight one around the edge.
    vec![shadow(10., 28., 0.45), shadow(2., 6., 0.3)]
}

/// Top of an album's or artist's page: cover, title, facts and buttons.
pub(super) fn page_header(
    cover: impl IntoElement,
    title: SharedString,
    facts: Div,
    buttons: Div,
) -> Div {
    div()
        .flex()
        .items_end()
        .gap_5()
        .px_6()
        .py_5()
        .child(cover)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .truncate()
                        .child(title),
                )
                .child(facts)
                .child(buttons.pt_3().flex().flex_wrap().items_center().gap_2()),
        )
}

/// An album's cover, with a button of `button` pixels to play it that shows
/// while the mouse is over `group`.
pub(super) fn playable_cover(
    ix: usize,
    album: &AlbumSummary,
    cover_px: f32,
    button: f32,
    group: SharedString,
    cx: &mut Context<MusicPlayer>,
) -> Div {
    let play_indices = album.track_indices.clone();
    let p = palette();
    let play = div()
        .id(("album-quick-play", ix))
        .absolute()
        .bottom(px(scaled(8.)))
        .right(px(scaled(8.)))
        .size(px(button))
        .rounded(px(CORNER))
        .bg(rgb(p.accent))
        .hover(move |s| s.bg(rgb(p.hover)))
        .opacity(0.)
        .group_hover(group, |s| s.opacity(1.))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Play, button * 0.45, p.on_accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.play_library_list(&play_indices, 0, cx);
        }));
    cover_tile(album.thumb.clone(), cover_px, Icon::Disc).child(play)
}

fn render_album_card(
    ix: usize,
    album: &AlbumSummary,
    cover_px: f32,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = album.key.clone();
    let group: SharedString = format!("album-{ix}").into();
    div()
        .id(("album-card", ix))
        .group(group.clone())
        .w(px(cover_px))
        .flex_none()
        .cursor_pointer()
        .flex()
        .flex_col()
        .child(playable_cover(ix, album, cover_px, scaled(40.), group, cx))
        .child(
            div()
                .pt_1p5()
                .truncate()
                .text_sm()
                .child(album.title.clone()),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .gap_2()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(div().min_w_0().truncate().child(album.artist.clone()))
                .children(album.year.map(|y| div().flex_none().child(y.to_string()))),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::AlbumDetail(key.clone()), cx);
        }))
}

impl MusicPlayer {
    /// How large (unscaled) the cover at the top of a page is: `full`, or less
    /// in a short window, so that there's room for songs. `below` is how tall
    /// what's between it and the songs is.
    pub(super) fn header_cover(&self, full: f32, below: f32) -> f32 {
        let page = self.window_height / ui_scale() - PLAYER_BAR_HEIGHT - TOPBAR_HEIGHT;
        (page - SONGS_ROOM - HEADER_PADDING - below).clamp(MIN_HEADER_COVER, full)
    }

    pub(crate) fn render_albums_grid(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let total = self.view_cache.visible_albums().len();
        if total == 0 {
            return self.no_matches("albums");
        }

        let gap = scaled(20.);
        let pad_x = scaled(24.);
        let usable =
            (f32::from(window.viewport_size().width) - self.sidebar_width() - pad_x * 2.).max(200.);
        let (cols, cover_px) = grid_columns(usable, card_min_width(usable, MIN_COVER, gap), gap);
        // The cover, two lines of text under it, and the space between rows.
        let row_h = cover_px + scaled(88.);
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
                            .pt(px(scaled(20.)))
                            .flex()
                            .items_start()
                            .gap(px(gap))
                            .children(
                                (start..end)
                                    .map(|ix| render_album_card(ix, &albums[ix], cover_px, cx)),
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

    pub(crate) fn render_album_detail(&self, key: AlbumKey, cx: &mut Context<Self>) -> AnyElement {
        let Some(album) = self
            .view_cache
            .all_albums
            .iter()
            .find(|a| a.key == key)
            .cloned()
        else {
            return empty_placeholder("That album isn't in your library any more", "");
        };

        let filtered: Vec<usize> = album
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        let artist_key = album.artist.to_lowercase();
        let has_real_artist = album.artist.as_ref() != UNKNOWN_ARTIST;
        let mut details = Vec::new();
        details.extend(album.year.map(|y| y.to_string()));
        details.push(format_count(album.track_indices.len(), "song"));
        if !album.total_duration.is_zero() {
            details.push(format_duration_long(album.total_duration));
        }
        let facts = div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("album-hero-artist")
                    .self_start()
                    .max_w_full()
                    .truncate()
                    .when(has_real_artist, |d| {
                        d.cursor_pointer()
                            .hover(|s| s.text_color(rgb(palette().hover)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.navigate(NavView::ArtistDetail(artist_key.clone()), cx);
                            }))
                    })
                    .text_color(rgb(TEXT))
                    .child(album.artist),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(with_alpha(TEXT, 0.8))
                    .child(details.join(", ")),
            );

        let buttons = play_buttons(album.track_indices, cx);

        // Like a playlist's: point at the cover to change it.
        let side = scaled(self.header_cover(ALBUM_HERO_ART, 0.));
        let cover = cover_tile(album.thumb, side, Icon::Disc)
            .shadow(cover_shadow(side))
            .id("album-cover-edit")
            .group("album-cover")
            .cursor_pointer()
            .tooltip(|_, cx| cx.new(|_| TextTooltip("Change cover".into())).into())
            .on_click(cx.listener(move |this, _, _, cx| this.open_album_cover_editor(&key, cx)))
            .child(
                div()
                    .absolute()
                    .bottom(px(scaled(8.)))
                    .right(px(scaled(8.)))
                    .size(px(scaled(36.)))
                    .rounded(px(CORNER))
                    .bg(rgb(PANEL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .opacity(0.)
                    .group_hover("album-cover", |s| s.opacity(1.))
                    .child(icon(Icon::Edit, scaled(17.), TEXT)),
            );

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(page_header(cover, album.title, facts, buttons))
            .child(self.render_library_track_list(Arc::from(filtered), true, false, cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_columns_fill_the_width() {
        assert_eq!(grid_columns(1000., 180., 20.), (5, 184.));
        // Never zero columns, however narrow.
        assert_eq!(grid_columns(100., 180., 20.), (1, 100.));
        for usable in [300, 777, 1280, 2560] {
            let (cols, w) = grid_columns(usable as f32, 180., 20.);
            let used = w * cols as f32 + 20. * (cols - 1) as f32;
            assert!(used <= usable as f32 && used > usable as f32 - cols as f32);
        }
    }
}
