//! The Artists grid and the page of one artist.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, Image, ScrollEvent, SharedString, Stateful, Window, div, prelude::*,
    px, relative, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView, ScrollTarget},
    },
    format::{format_count, format_duration_long},
    library::{self, AlbumSummary, ArtistSummary},
    theme::{CORNER, LINE_ALPHA, MUTED, TEXT, row_hover, scaled, with_alpha},
    ui::{
        albums::{
            CardGrid, card_min_width, cover_tile, grid_columns, more_button, page_cover,
            page_header, phone_card_text, phone_grid, playable_cover, with_menu,
        },
        cover_shadow::with_shadow,
        cover_viewer::CoverOf,
        icons::Icon,
        songs::{SongTable, play_buttons},
        widgets::{action_btn, empty_placeholder},
    },
};

/// Narrowest an artist gets before a column is dropped (unscaled).
const MIN_ARTIST_W: f32 = 280.;

pub(super) struct ArtistHeader {
    /// Unscaled.
    pub(super) picture: f32,
    small_albums: bool,
}

fn artist_facts(artist: &ArtistSummary) -> String {
    format!(
        "{}, {}",
        format_count(artist.album_count, "album"),
        format_count(artist.track_indices.len(), "song"),
    )
}

/// An artist in a phone's grid, which looks like the one of albums.
fn render_artist_card(
    ix: usize,
    artist: &ArtistSummary,
    picture: Option<Arc<Image>>,
    width: f32,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = artist.key.clone();
    div()
        .id(("artist", ix))
        .w(px(width))
        .flex_none()
        .child(cover_tile(picture, width, Icon::Users))
        .child(phone_card_text(
            artist.name.clone(),
            div().truncate().child(artist_facts(artist)),
        ))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::ArtistDetail(key.clone()), cx);
        }))
}

fn render_artist(
    ix: usize,
    artist: &ArtistSummary,
    picture: Option<Arc<Image>>,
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
        .hover(|s| s.bg(row_hover()))
        .flex()
        .items_center()
        .gap_3()
        .child(cover_tile(picture, scaled(72.), Icon::Users))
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
                        .child(artist_facts(artist)),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::ArtistDetail(key.clone()), cx);
        }))
}

/// The picture on an artist's page.
const PICTURE: f32 = 240.;
/// How tall the row of albums under it is.
const ALBUMS_HEIGHT: f32 = 233.;
/// The same with small covers, for a window too short for the large ones.
const SMALL_ALBUMS_HEIGHT: f32 = 88.;
/// With less room for the picture than this, the albums get small. It's no
/// larger with those either, so that it only ever shrinks with the window.
const SMALL_PICTURE: f32 = 120.;

/// One of the albums on an artist's page, in a short window: the title and year
/// are beside a small cover.
fn render_small_artist_album(
    ix: usize,
    album: &AlbumSummary,
    compact: bool,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = album.key.clone();
    let group: SharedString = format!("artist-album-{ix}").into();
    let card = div()
        .id(("artist-album", ix))
        .group(group.clone())
        .w(px(scaled(210.)))
        .flex_none()
        .cursor_pointer()
        .flex()
        .items_center()
        .gap_2p5()
        .child(playable_cover(
            ix,
            album,
            scaled(56.),
            scaled(28.),
            group,
            compact,
            cx,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_xs()
                .line_height(relative(1.3))
                .child(
                    div()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .line_clamp(2)
                        .text_ellipsis()
                        .child(album.title.clone()),
                )
                .children(
                    album
                        .year
                        .map(|y| div().text_color(rgb(MUTED)).child(y.to_string())),
                ),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::AlbumDetail(key.clone()), cx);
        }));
    with_menu(card, ContextTarget::Album(album.key.clone()), cx)
}

/// One of the albums on an artist's page. The title gets two lines, so that
/// most can be read in full.
fn render_artist_album(
    ix: usize,
    album: &AlbumSummary,
    compact: bool,
    cx: &mut Context<MusicPlayer>,
) -> Stateful<Div> {
    let key = album.key.clone();
    let group: SharedString = format!("artist-album-{ix}").into();
    let cover = scaled(120.);
    let card = div()
        .id(("artist-album", ix))
        .group(group.clone())
        .w(px(cover))
        .flex_none()
        .cursor_pointer()
        .child(playable_cover(
            ix,
            album,
            cover,
            scaled(34.),
            group,
            compact,
            cx,
        ))
        .child(
            div()
                .mt_2()
                .text_xs()
                .line_height(relative(1.3))
                .font_weight(gpui::FontWeight::MEDIUM)
                .line_clamp(2)
                .text_ellipsis()
                .child(album.title.clone()),
        )
        .children(album.year.map(|y| {
            div()
                .mt_0p5()
                .text_xs()
                .line_height(relative(1.3))
                .text_color(rgb(MUTED))
                .child(y.to_string())
        }))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(NavView::AlbumDetail(key.clone()), cx);
        }));
    with_menu(card, ContextTarget::Album(album.key.clone()), cx)
}

impl MusicPlayer {
    pub(crate) fn render_artists_grid(
        &self,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let total = self.view_cache.visible_artists().len();
        if total == 0 {
            return self.no_matches("artists");
        }

        let compact = self.compact_layout();
        let CardGrid {
            cols,
            width,
            gap,
            pad_x,
            top,
            row_h,
        } = if compact {
            phone_grid(self.window_width)
        } else {
            let (gap, pad_x) = (scaled(8.), scaled(16.));
            let usable = (self.window_width - self.sidebar_width() - pad_x * 2.).max(200.);
            let least = card_min_width(usable, MIN_ARTIST_W, gap);
            let (cols, width) = grid_columns(usable, least, gap);
            CardGrid {
                cols,
                width,
                gap,
                pad_x,
                top: 0.,
                row_h: scaled(100.),
            }
        };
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
                            .pt(px(top))
                            .flex()
                            .map(|d| {
                                if compact {
                                    d.items_start()
                                } else {
                                    d.items_center()
                                }
                            })
                            .gap(px(gap))
                            .children((start..end).map(|ix| {
                                let artist = &artists[ix];
                                let picture = this.artist_picture(artist);
                                if compact {
                                    render_artist_card(ix, artist, picture, width, cx)
                                } else {
                                    render_artist(ix, artist, picture, width, cx)
                                }
                            }))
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

    /// How large the open artist's picture and albums are.
    pub(super) fn artist_header(&self) -> ArtistHeader {
        let albums = self.view_cache.artist_albums.as_ref();
        let show_albums = self.settings.artist_albums
            && albums.is_some_and(|(key, albums)| {
                !albums.is_empty() && self.nav == NavView::ArtistDetail(key.clone())
            });
        let below = if show_albums { ALBUMS_HEIGHT } else { 0. };
        if self.compact_layout() {
            return ArtistHeader {
                picture: 184.,
                small_albums: show_albums,
            };
        }
        let beside_large = self.header_cover(PICTURE, below);
        let small_albums = show_albums && beside_large < SMALL_PICTURE;
        ArtistHeader {
            picture: if small_albums {
                self.header_cover(SMALL_PICTURE, SMALL_ALBUMS_HEIGHT)
            } else {
                beside_large
            },
            small_albums,
        }
    }

    pub(crate) fn render_artist_detail(
        &self,
        key: String,
        _window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(artist) = self
            .view_cache
            .all_artists
            .iter()
            .find(|a| a.key == key)
            .cloned()
        else {
            return empty_placeholder("That artist isn't in your library any more", "");
        };

        let songs = self.view_cache.songs_of_artist_arc(&key);
        let filtered: Vec<usize> = songs
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        // This artist's albums, oldest first, precomputed in ViewCache.
        let artist_albums: Vec<&library::AlbumSummary> = self
            .view_cache
            .artist_albums
            .as_ref()
            .filter(|(k, _)| k == &key)
            .map(|(_, indices)| {
                indices
                    .iter()
                    .filter_map(|&ix| self.view_cache.all_albums.get(ix))
                    .collect()
            })
            .unwrap_or_default();

        let facts = div()
            .text_sm()
            .text_color(with_alpha(TEXT, 0.8))
            .child(format!(
                "{}, {}, {}",
                format_count(artist.album_count, "album"),
                format_count(artist.track_indices.len(), "song"),
                format_duration_long(artist.total_duration)
            ));

        let show_albums = self.settings.artist_albums;
        let buttons = play_buttons(songs, cx).when(!artist_albums.is_empty(), |buttons| {
            let label = if show_albums {
                "Hide albums"
            } else {
                "Show albums"
            };
            buttons.child(
                action_btn("toggle-artist-albums", Some(Icon::Disc), label, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.change(|s| s.artist_albums = !s.artist_albums, cx);
                    }),
                ),
            )
        });
        let target = ContextTarget::Artist(key.clone());
        let buttons = buttons.child(more_button(target.clone(), cx));

        let compact = self.compact_layout();
        let show_albums = show_albums && !artist_albums.is_empty();
        let header = self.artist_header();
        let small_albums = header.small_albums;
        let picture = self.artist_picture(&artist);
        let side = scaled(header.picture);
        let tile = cover_tile(picture.clone(), side, Icon::Users);
        let tile = page_cover(tile, CoverOf::Artist(key), target, cx);
        let picture = with_shadow(tile, picture.as_ref(), side);

        // One row, side to side, so the songs keep the room below.
        let albums = show_albums.then(|| {
            div()
                .id("artist-albums-strip")
                .flex_none()
                .overflow_x_scroll()
                // Up and down is for the whole page.
                .when(compact, |mut d| {
                    d.style().restrict_scroll_to_axis = Some(true);
                    d
                })
                .track_scroll(&self.artist_albums_smooth.handle)
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    this.close_context_menu(cx);
                    this.artist_albums_smooth.on_scroll(ev.delta.precise());
                    cx.notify();
                }))
                .map(|d| if compact { d.px_4() } else { d.px_6() })
                .map(|d| if small_albums { d.py_3() } else { d.py_4() })
                .flex()
                .items_start()
                .gap(px(scaled(if compact { 12. } else { 20. })))
                .children(artist_albums.into_iter().enumerate().map(|(i, album)| {
                    if small_albums {
                        render_small_artist_album(i, album, compact, cx)
                    } else {
                        render_artist_album(i, album, compact, cx)
                    }
                }))
        });

        let header = div()
            .flex_none()
            .flex()
            .flex_col()
            .child(page_header(picture, artist.name, facts, buttons, compact))
            .when_some(albums, |page, albums| {
                let line = || {
                    div()
                        .flex_none()
                        .h(px(1.))
                        .bg(with_alpha(0xffffff, LINE_ALPHA))
                };
                page.child(line()).child(albums).child(line())
            })
            .child(self.render_sort_header(filtered.len(), SongTable::Artist, cx));
        let songs = Arc::from(filtered);
        if compact {
            let header = Some(header.into_any_element());
            return self.render_library_track_list(songs, false, false, header, cx);
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.render_library_track_list(songs, false, false, None, cx))
            .into_any_element()
    }
}
