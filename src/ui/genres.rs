//! Genres and Years browsing grids and their detail pages.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, MouseButton, ScrollEvent, SharedString, Stateful, Window, div,
    prelude::*, px, rgb, uniform_list,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, ScrollTarget},
    },
    format::{format_count, format_duration_long},
    library::{self, GenreSummary, YearSummary},
    settings::palette,
    theme::{BUTTON, BUTTON_HOVER, CORNER, MUTED, PANEL, TEXT, scaled},
    ui::{
        albums::{cover_tile, grid_columns, page_header},
        icons::{Icon, icon},
        widgets::{action_btn, empty_placeholder, text_btn},
    },
};

const MIN_CARD: f32 = 172.;

fn browse_tabs(active_years: bool, cx: &mut Context<MusicPlayer>) -> Div {
    let p = palette();
    let tab = |id: &'static str, label: &'static str, active: bool, target: NavView| {
        div()
            .id(id)
            .px_3()
            .py_1()
            .rounded(px(CORNER))
            .text_xs()
            .font_weight(gpui::FontWeight::MEDIUM)
            .cursor_pointer()
            .map(|d| {
                if active {
                    d.bg(rgb(p.accent)).text_color(rgb(p.on_accent))
                } else {
                    d.bg(rgb(BUTTON))
                        .text_color(rgb(TEXT))
                        .hover(|s| s.bg(rgb(BUTTON_HOVER)))
                }
            })
            .child(label)
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(target.clone(), cx)))
    };

    div()
        .flex()
        .items_center()
        .gap_2()
        .px_6()
        .pt_3()
        .pb_1()
        .child(tab("browse-tab-genres", "Genres", !active_years, NavView::Genres))
        .child(tab("browse-tab-years", "Years", active_years, NavView::Years))
}

struct BrowseCard {
    id_prefix: &'static str,
    play_prefix: &'static str,
    ix: usize,
    title: SharedString,
    subtitle: String,
    thumb: Option<Arc<gpui::Image>>,
    play_indices: Vec<usize>,
    target: NavView,
    cover_px: f32,
    missing: Icon,
}

fn render_browse_card(card: BrowseCard, cx: &mut Context<MusicPlayer>) -> Stateful<Div> {
    let BrowseCard {
        id_prefix,
        play_prefix,
        ix,
        title,
        subtitle,
        thumb,
        play_indices,
        target,
        cover_px,
        missing,
    } = card;
    let p = palette();
    let group: SharedString = format!("{id_prefix}-{ix}").into();

    let play = div()
        .id((play_prefix, ix))
        .absolute()
        .bottom(px(scaled(8.)))
        .right(px(scaled(8.)))
        .size(px(scaled(40.)))
        .rounded(px(CORNER))
        .bg(rgb(p.accent))
        .hover(move |s| s.bg(rgb(p.hover)))
        .opacity(0.)
        .group_hover(group.clone(), |s| s.opacity(1.))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Play, scaled(18.), p.on_accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|_, _, _, cx| cx.stop_propagation()),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.play_library_list(&play_indices, 0, cx);
        }));

    div()
        .id((id_prefix, ix))
        .group(group)
        .w(px(cover_px))
        .flex_none()
        .cursor_pointer()
        .flex()
        .flex_col()
        .child(cover_tile(thumb, cover_px, missing).child(play))
        .child(div().pt_1p5().truncate().text_sm().child(title))
        .child(
            div()
                .truncate()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(subtitle),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.navigate(target.clone(), cx);
        }))
}

impl MusicPlayer {
    pub(crate) fn render_genres_grid(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let header = browse_tabs(false, cx);
        let count = self.view_cache.visible_genres().len();
        if count == 0 {
            let body = if self.search_query.trim().is_empty() {
                empty_placeholder(
                    "No genre tags found",
                    "Songs with a Genre tag will appear here after scanning.",
                )
            } else {
                self.no_matches("genres")
            };
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(header)
                .child(body)
                .into_any_element();
        }

        let gap = scaled(20.);
        let pad = scaled(24.);
        let usable = (self.page_width() - pad * 2.).max(scaled(MIN_CARD));
        let (cols, cover_px) = grid_columns(usable, scaled(MIN_CARD), gap);
        let row_count = count.div_ceil(cols);

        let list = uniform_list(
            "genres-grid",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let genres: &[GenreSummary] = this.view_cache.visible_genres();
                range
                    .map(|row_ix| {
                        let start = row_ix * cols;
                        let end = (start + cols).min(genres.len());
                        div()
                            .w_full()
                            .px(px(pad))
                            .pt(px(if row_ix == 0 { scaled(12.) } else { 0. }))
                            .pb(px(gap))
                            .flex()
                            .gap(px(gap))
                            .children((start..end).map(|i| {
                                let g = &genres[i];
                                render_browse_card(
                                    BrowseCard {
                                        id_prefix: "genre-card",
                                        play_prefix: "genre-card-play",
                                        ix: i,
                                        title: g.name.clone(),
                                        subtitle: format_count(g.track_indices.len(), "song"),
                                        thumb: g.thumb.clone(),
                                        play_indices: g.track_indices.clone(),
                                        target: NavView::GenreDetail(g.key.clone()),
                                        cover_px,
                                        missing: Icon::Compass,
                                    },
                                    cx,
                                )
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .track_scroll(&self.grid_scroll)
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.grid_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.with_scrollbar(list.into_any_element(), ScrollTarget::Grid, cx))
            .into_any_element()
    }

    pub(crate) fn render_years_grid(&self, _window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self.library_tracks.is_empty() {
            return self.render_empty_library(cx);
        }
        let header = browse_tabs(true, cx);
        let count = self.view_cache.visible_years().len();
        if count == 0 {
            let body = if self.search_query.trim().is_empty() {
                empty_placeholder(
                    "No release years found",
                    "Songs with a Year tag will appear here.",
                )
            } else {
                self.no_matches("years")
            };
            return div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(header)
                .child(body)
                .into_any_element();
        }

        let gap = scaled(20.);
        let pad = scaled(24.);
        let usable = (self.page_width() - pad * 2.).max(scaled(MIN_CARD));
        let (cols, cover_px) = grid_columns(usable, scaled(MIN_CARD), gap);
        let row_count = count.div_ceil(cols);

        let list = uniform_list(
            "years-grid",
            row_count,
            cx.processor(move |this, range: std::ops::Range<usize>, _window, cx| {
                let years: &[YearSummary] = this.view_cache.visible_years();
                range
                    .map(|row_ix| {
                        let start = row_ix * cols;
                        let end = (start + cols).min(years.len());
                        div()
                            .w_full()
                            .px(px(pad))
                            .pt(px(if row_ix == 0 { scaled(12.) } else { 0. }))
                            .pb(px(gap))
                            .flex()
                            .gap(px(gap))
                            .children((start..end).map(|i| {
                                let y = &years[i];
                                render_browse_card(
                                    BrowseCard {
                                        id_prefix: "year-card",
                                        play_prefix: "year-card-play",
                                        ix: i,
                                        title: y.year.to_string().into(),
                                        subtitle: format_count(y.track_indices.len(), "song"),
                                        thumb: y.thumb.clone(),
                                        play_indices: y.track_indices.clone(),
                                        target: NavView::YearDetail(y.year),
                                        cover_px,
                                        missing: Icon::Disc,
                                    },
                                    cx,
                                )
                            }))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .track_scroll(&self.grid_scroll)
        .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
            this.grid_smooth.on_scroll(ev.delta.precise());
            cx.notify();
        }));

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.with_scrollbar(list.into_any_element(), ScrollTarget::Grid, cx))
            .into_any_element()
    }

    pub(crate) fn render_genre_detail(&self, key: String, cx: &mut Context<Self>) -> AnyElement {
        let Some(genre) = self
            .view_cache
            .all_genres
            .iter()
            .find(|g| g.key == key)
            .cloned()
        else {
            return empty_placeholder("That genre isn't in your library any more", "");
        };
        let filtered: Vec<usize> = genre
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        let facts = div().text_sm().text_color(rgb(MUTED)).child(format!(
            "{}, {}",
            format_count(genre.track_indices.len(), "song"),
            format_duration_long(genre.total_duration)
        ));
        let songs = Arc::new(genre.track_indices);
        let (to_play, to_shuffle, to_queue) = (songs.clone(), songs.clone(), songs);
        let buttons = div()
            .child(
                action_btn("genre-play", Some(Icon::Play), "Play", true).on_click(
                    cx.listener(move |this, _, _, cx| this.play_library_list(&to_play, 0, cx)),
                ),
            )
            .child(
                action_btn("genre-shuffle", Some(Icon::Shuffle), "Shuffle", false).on_click(
                    cx.listener(move |this, _, _, cx| this.shuffle_library_list(&to_shuffle, cx)),
                ),
            )
            .child(text_btn("genre-enqueue", "Add to queue").on_click(
                cx.listener(move |this, _, _, cx| this.enqueue_library_indices(&to_queue, cx)),
            ));

        let header = page_header(
            cover_tile(genre.thumb, scaled(160.), Icon::Compass),
            genre.name,
            facts,
            buttons,
        )
        .border_b_1()
        .border_color(rgb(PANEL));

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.render_library_track_list(Arc::from(filtered), false, false, None, cx))
            .into_any_element()
    }

    pub(crate) fn render_year_detail(&self, year: u32, cx: &mut Context<Self>) -> AnyElement {
        let Some(entry) = self
            .view_cache
            .all_years
            .iter()
            .find(|y| y.year == year)
            .cloned()
        else {
            return empty_placeholder("No songs from that year any more", "");
        };
        let filtered: Vec<usize> = entry
            .track_indices
            .iter()
            .copied()
            .filter(|&ix| library::matches_query(&self.library_tracks[ix], &self.search_query))
            .collect();

        let facts = div().text_sm().text_color(rgb(MUTED)).child(format!(
            "{}, {}",
            format_count(entry.track_indices.len(), "song"),
            format_duration_long(entry.total_duration)
        ));
        let songs = Arc::new(entry.track_indices);
        let (to_play, to_shuffle, to_queue) = (songs.clone(), songs.clone(), songs);
        let buttons = div()
            .child(
                action_btn("year-play", Some(Icon::Play), "Play", true).on_click(
                    cx.listener(move |this, _, _, cx| this.play_library_list(&to_play, 0, cx)),
                ),
            )
            .child(
                action_btn("year-shuffle", Some(Icon::Shuffle), "Shuffle", false).on_click(
                    cx.listener(move |this, _, _, cx| this.shuffle_library_list(&to_shuffle, cx)),
                ),
            )
            .child(text_btn("year-enqueue", "Add to queue").on_click(
                cx.listener(move |this, _, _, cx| this.enqueue_library_indices(&to_queue, cx)),
            ));

        let header = page_header(
            cover_tile(entry.thumb, scaled(160.), Icon::Disc),
            year.to_string().into(),
            facts,
            buttons,
        )
        .border_b_1()
        .border_color(rgb(PANEL));

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.render_library_track_list(Arc::from(filtered), false, false, None, cx))
            .into_any_element()
    }
}
