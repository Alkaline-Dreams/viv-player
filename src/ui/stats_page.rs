//! The Stats page: how much was listened to, when, and to what the most.

use std::{sync::Arc, time::Duration};

use gpui::{
    AnyElement, Context, Div, Image, ObjectFit, ScrollEvent, SharedString, Stateful, div,
    prelude::*, px, relative, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{ContextTarget, NavView, ScrollTarget},
    },
    format::{format_count, format_duration_long, format_number},
    history::stats::{Column, Period, Stats, Top, TopKey},
    settings::palette,
    theme::{CORNER, DIM, LINE_ALPHA, MUTED, TEXT, TRACK_BG, row_hover, scaled, with_alpha},
    ui::{
        decoded_images::art_once_scaled,
        widgets::{empty_placeholder, thumbnail},
    },
};

/// How tall a chart's columns can get.
const PLOT_HEIGHT: f32 = 150.;
/// Room for the times beside it.
const SCALE_WIDTH: f32 = 58.;
/// Narrower than this, charts and lists go under each other.
const CHART_MIN_WIDTH: f32 = 380.;
const LIST_MIN_WIDTH: f32 = 270.;

/// The time at the top of a chart whose tallest column is `most`. That and half
/// of it are easy to read.
fn top_of_scale(most: Duration) -> Duration {
    const MINUTES: [u64; 12] = [2, 10, 20, 30, 60, 120, 240, 360, 600, 720, 1200, 2400];
    let most = most.as_secs().div_ceil(60);
    let minutes = MINUTES.into_iter().find(|&top| top >= most);
    let minutes = minutes.unwrap_or_else(|| {
        // 60, 80, 100, 200, 400, 600, 800, 1000, 2000 hours and so on.
        let hours = most.div_ceil(60);
        let step = 10_u64.pow(hours.ilog10());
        let step = if hours <= step { step } else { 2 * step };
        hours.div_ceil(step) * step * 60
    });
    Duration::from_secs(minutes * 60)
}

/// "10 min" or "2 hr".
fn scale_label(time: Duration) -> String {
    let minutes = time.as_secs() / 60;
    if minutes < 60 {
        format!("{minutes} min")
    } else {
        format!("{} hr", format_number((minutes / 60) as usize))
    }
}

fn heard_label(time: Duration) -> String {
    match time.as_secs() {
        0 => "nothing".to_string(),
        1..60 => "under a minute".to_string(),
        _ => format_duration_long(time),
    }
}

fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into())
}

fn figure(value: String, label: &'static str) -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .child(
            div()
                .text_2xl()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .child(value),
        )
        .child(div().text_sm().text_color(rgb(MUTED)).child(label))
}

fn top_cover(cover: Option<Arc<Image>>, size: f32) -> Div {
    let Some(cover) = cover else {
        return thumbnail(None, size);
    };
    div()
        .flex_none()
        .size(px(size))
        .rounded(px(CORNER))
        .bg(rgb(TRACK_BG))
        .children(art_once_scaled(cover, size).map(|art| {
            art.size_full()
                .rounded(px(CORNER))
                .object_fit(ObjectFit::Cover)
        }))
}

impl MusicPlayer {
    /// Picks the time the page is about.
    pub(crate) fn render_period_dropdown(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = self.settings.stats_period;
        self.render_dropdown(
            "stats-period",
            current.label(),
            Period::ALL.map(|period| (period.label(), period == current, period)),
            |this, &period, cx| {
                this.settings.stats_period = period;
                this.play_log.hovered_column = None;
                this.load_stats(cx);
            },
            |_| {},
            cx,
        )
        .w(px(scaled(170.)))
    }

    pub(crate) fn render_stats(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(stats) = &self.play_log.stats else {
            // Nothing for the moment it takes to read them.
            return if self.play_log.stats_loaded {
                empty_placeholder("Nothing played yet", "")
            } else {
                div().flex_1().into_any_element()
            };
        };
        if stats.heard.is_zero() {
            return empty_placeholder(
                match stats.period {
                    Period::Week => "Nothing played this week",
                    Period::Month => "Nothing played this month",
                    Period::Year => "Nothing played this year",
                    Period::All => "Nothing played yet",
                },
                "",
            );
        }

        let compact = self.compact_layout();
        let figures = div()
            .flex()
            .flex_wrap()
            .map(|d| if compact { d.gap_x_6() } else { d.gap_x_10() })
            .gap_y_3()
            .child(figure(heard_label(stats.heard), "Listened"))
            .child(figure(format_number(stats.plays), "Plays"))
            .child(figure(format_number(stats.songs), "Songs"))
            .child(figure(format_number(stats.artists), "Artists"));
        let over_time = match stats.unit {
            "month" => "By month",
            "year" => "By year",
            _ => "By day",
        };
        let charts = div()
            .flex()
            .flex_wrap()
            .gap_x_10()
            .gap_y_8()
            .child(self.render_columns(over_time, &stats.over_time, cx))
            .child(self.render_columns("By time of day", &stats.by_hour, cx));

        let content = div()
            .id("stats-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.stats_smooth.handle)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                this.close_context_menu(cx);
                this.stats_smooth.on_scroll(ev.delta.precise());
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_8()
                    .map(|d| {
                        if compact {
                            d.px_4().py_4()
                        } else {
                            d.px_6().py_5()
                        }
                    })
                    .child(figures)
                    .child(charts)
                    .child(self.render_top_lists(stats, cx)),
            );
        self.with_scrollbar(content.into_any_element(), ScrollTarget::Stats, cx)
    }

    /// A column for each part of the time, as tall as that was listened for. The
    /// one under the pointer is named above them.
    fn render_columns(
        &self,
        title: &'static str,
        columns: &[Column],
        cx: &mut Context<Self>,
    ) -> Div {
        let p = palette();
        let most = columns.iter().map(|c| c.heard).max().unwrap_or_default();
        let top = top_of_scale(most);
        let hovered = self.play_log.hovered_column;
        let hovered = hovered.filter(|(chart, _)| *chart == title);
        let hovered = hovered.map(|(_, ix)| ix);
        let named = hovered.and_then(|ix| columns.get(ix));

        let bars = columns.iter().enumerate().map(|(ix, column)| {
            let share = column.heard.as_secs_f32() / top.as_secs_f32();
            let lit = hovered == Some(ix);
            div()
                .id((title, ix))
                .flex_1()
                .min_w_0()
                .h_full()
                .px(px(1.))
                .flex()
                .items_end()
                .justify_center()
                .when(lit, |d| d.bg(with_alpha(0xffffff, 0.05)))
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    let hovered = &mut this.play_log.hovered_column;
                    if *over {
                        *hovered = Some((title, ix));
                    } else if *hovered == Some((title, ix)) {
                        *hovered = None;
                    }
                    cx.notify();
                }))
                .when(!column.heard.is_zero(), |d| {
                    d.child(
                        div()
                            .w_full()
                            .max_w(px(scaled(24.)))
                            .h(relative(share))
                            .min_h(px(2.))
                            .rounded_t(px(CORNER))
                            .bg(rgb(if lit { p.hover } else { p.accent })),
                    )
                })
        });
        let line = |at: f32| {
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(relative(at))
                .h(px(1.))
                .bg(with_alpha(0xffffff, LINE_ALPHA))
        };
        let scale = |at: f32, time: Duration| {
            div()
                .absolute()
                .right(px(scaled(10.)))
                .top(px((scaled(PLOT_HEIGHT) * at - scaled(9.)).round()))
                .whitespace_nowrap()
                .text_xs()
                .line_height(px(scaled(18.)))
                .text_color(rgb(DIM))
                .child(scale_label(time))
        };
        let names = columns.iter().map(|column| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_center()
                .child(div().flex_none().child(column.label.clone()))
        });

        div()
            .flex_grow(1.)
            .flex_shrink(1.)
            .flex_basis(px(scaled(CHART_MIN_WIDTH)))
            .min_w_0()
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .justify_between()
                    .gap_3()
                    .pb_4()
                    .child(heading(title).flex_none())
                    .children(named.map(|column| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(format!("{}: {}", column.name, heard_label(column.heard)))
                    })),
            )
            .child(
                div()
                    .flex()
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(px(scaled(SCALE_WIDTH)))
                            .child(scale(0., top))
                            .child(scale(0.5, top / 2)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .relative()
                                    .h(px(scaled(PLOT_HEIGHT)))
                                    .child(line(0.))
                                    .child(line(0.5))
                                    .child(line(1.))
                                    .child(div().relative().size_full().flex().children(bars)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .pt_1p5()
                                    .text_xs()
                                    .text_color(rgb(DIM))
                                    .whitespace_nowrap()
                                    .children(names),
                            ),
                    ),
            )
    }

    fn render_top_lists(&self, stats: &Stats, cx: &mut Context<Self>) -> Div {
        let lists = [
            ("Top songs", "top-song", &stats.top_songs),
            ("Top artists", "top-artist", &stats.top_artists),
            ("Top albums", "top-album", &stats.top_albums),
        ];
        div()
            .flex()
            .flex_wrap()
            .gap_x_6()
            .gap_y_8()
            .children(lists.map(|(title, id, list)| {
                let rows = list.iter().enumerate();
                div()
                    .flex_grow(1.)
                    .flex_shrink(1.)
                    .flex_basis(px(scaled(LIST_MIN_WIDTH)))
                    .min_w_0()
                    .child(heading(title).pb_1())
                    .when(list.is_empty(), |d| {
                        d.child(
                            div()
                                .text_sm()
                                .text_color(rgb(MUTED))
                                .child("No song was heard for long enough"),
                        )
                    })
                    .children(rows.map(|(ix, top)| self.render_top(id, ix, top, cx)))
            }))
    }

    fn render_top(
        &self,
        id: &'static str,
        ix: usize,
        top: &Top,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let track = top.song.as_ref().and_then(|path| {
            let ix = self.library_by_path.get(path)?;
            Some(&self.library_tracks[*ix])
        });
        let chosen = match &top.key {
            TopKey::Artist(key) => self.library_store.artist_pictures.get(key),
            _ => None,
        };
        let cover = chosen
            .and_then(|picture| self.custom_covers.get(picture).cloned())
            .or_else(|| track?.thumb.clone());
        let song = track.map(|track| track.path.clone());
        let (key, menu_song) = (top.key.clone(), song.clone());
        div()
            .id((id, ix))
            .flex()
            .items_center()
            .gap_2p5()
            .h(px(scaled(56.)))
            // The covers line up with the heading.
            .mx(px(scaled(-6.)))
            .px(px(scaled(6.)))
            .rounded(px(CORNER))
            .child(top_cover(cover, scaled(42.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(TEXT))
                            .child(top.name.clone()),
                    )
                    .child(div().truncate().text_xs().text_color(rgb(MUTED)).child(
                        match &top.by {
                            Some(by) => by.clone(),
                            None => heard_label(top.heard).into(),
                        },
                    )),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format_count(top.plays as usize, "play")),
            )
            // Songs that aren't in the library any more stay listed.
            .when_some(song, |d, song| {
                d.cursor_pointer()
                    .hover(|s| s.bg(row_hover()))
                    .on_click(cx.listener(move |this, _, _, cx| match &key {
                        TopKey::Song => this.play_top_songs(&song, cx),
                        TopKey::Artist(key) => {
                            this.navigate(NavView::ArtistDetail(key.clone()), cx);
                        }
                        TopKey::Album(key) => this.navigate(NavView::AlbumDetail(key.clone()), cx),
                    }))
            })
            .when_some(menu_song.filter(|_| top.key == TopKey::Song), |d, path| {
                d.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                        let target = ContextTarget::Library {
                            path: path.clone(),
                            playlist_row: None,
                        };
                        this.open_context_menu(target, ev.position, cx);
                        cx.stop_propagation();
                    }),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales_end_at_round_times_with_round_halves() {
        let top = |minutes: u64| scale_label(top_of_scale(Duration::from_secs(minutes * 60)));
        let tops = [1, 11, 31, 61, 200, 601, 700].map(top);
        assert_eq!(
            tops,
            ["2 min", "20 min", "1 hr", "2 hr", "4 hr", "12 hr", "12 hr"]
        );
        let hours = [41, 81, 100, 101, 950, 1001].map(|hours| top(hours * 60));
        assert_eq!(
            hours,
            [
                "60 hr", "100 hr", "100 hr", "200 hr", "1,000 hr", "2,000 hr"
            ]
        );
        for minutes in 1..20_000 {
            let most = Duration::from_secs(minutes * 60);
            let top = top_of_scale(most);
            assert!(top >= most && top <= most * 5, "{minutes}");
            assert_eq!(top.as_secs() % 120, 0);
        }
    }
}
