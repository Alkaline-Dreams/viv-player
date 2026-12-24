//! The transition to and from the Lyrics and Queue pages. The queue fades in as
//! it rises a little. The lyrics come in line by line over their background,
//! which only fades: see [`crate::lyrics::swap`]. The page that was open fades
//! out meanwhile.

use std::time::{Duration, Instant};

use gpui::{AnyElement, Context, Window, div, prelude::*, px};

use crate::{
    app::{MusicPlayer, state::NavView},
    lyrics::swap::{Entrance, Start},
    theme::scaled,
    ui::topbar::TOPBAR_HEIGHT,
};

/// How long a page takes to fade out, and the one behind it to show.
const LEAVE: Duration = Duration::from_millis(140);
/// How long the lyrics or the queue take to fade in.
const ENTER: Duration = Duration::from_millis(220);
/// How long the queue takes to rise, and from how far below.
const RISE: Duration = Duration::from_millis(320);
const RISE_FROM: f32 = 36.;

/// The color at the top of a page.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Wash {
    /// On the left and right, or none for a hint of the accent color.
    pub(crate) colors: Option<(u32, u32)>,
    /// Unscaled.
    pub(crate) height: f32,
}

/// The page that was open, on its way out.
pub(crate) struct PageChange {
    from: NavView,
    /// The lyrics have none.
    wash: Option<Wash>,
    /// How visible it was, if it hadn't quite come in yet.
    visible: f32,
    since: Instant,
}

/// How far along something is that takes `time`, from 0 to 1.
fn part(since: Duration, time: Duration) -> f32 {
    (since.as_secs_f32() / time.as_secs_f32()).min(1.)
}

/// How far below its place the queue is, from 1 to 0: quick at first, then
/// settling.
fn below(since: Duration) -> f32 {
    (1. - part(since, RISE)).powi(4)
}

/// These pages come in over the others, and go away again.
fn comes_in(page: &NavView) -> bool {
    matches!(page, NavView::Lyrics | NavView::Queue)
}

impl MusicPlayer {
    /// Another page is about to be opened from the one that's open now.
    pub(crate) fn begin_page_change(&mut self, to: &NavView) {
        self.end_page_change();
        // Full screen already shows the lyrics, and the window is about to change.
        if self.full_view.window_is_full || !(comes_in(to) || comes_in(&self.nav)) {
            return;
        }
        self.page_change = Some(PageChange {
            wash: self.page_wash(),
            visible: self.page_opacity(),
            from: self.nav.clone(),
            since: Instant::now(),
        });
        if *to == NavView::Lyrics {
            self.lyrics_entered = Some(Entrance::Opened(Instant::now(), Start::Waiting));
        }
    }

    fn end_page_change(&mut self) {
        if let Some(change) = self.page_change.take()
            && change.from == NavView::Stats
            && self.nav != NavView::Stats
        {
            self.drop_stats();
        }
    }

    pub(crate) fn step_page_change(&mut self, window: &Window) {
        let Some(change) = &self.page_change else {
            return;
        };
        // Once more after it's over, for what's drawn apart from the page.
        window.request_animation_frame();
        if change.since.elapsed() >= RISE.max(ENTER).max(LEAVE) {
            self.end_page_change();
        }
    }

    /// How visible the open page is.
    pub(crate) fn page_opacity(&self) -> f32 {
        self.page_change.as_ref().map_or(1., |change| {
            let time = if comes_in(&self.nav) { ENTER } else { LEAVE };
            part(change.since.elapsed(), time)
        })
    }

    /// How visible the page that was just left is.
    fn leaving_page_opacity(&self) -> f32 {
        self.page_change.as_ref().map_or(0., |change| {
            // Mostly gone by the time there's something to read on the next.
            change.visible * (1. - part(change.since.elapsed(), LEAVE)).powi(2)
        })
    }

    fn leaving_lyrics(&self) -> bool {
        self.page_change
            .as_ref()
            .is_some_and(|change| change.from == NavView::Lyrics)
    }

    /// Lyrics are showing, or are just fading out.
    pub(crate) fn lyrics_on_screen(&self) -> bool {
        self.lyrics_showing() || self.leaving_lyrics()
    }

    /// How visible the lyrics' background is.
    pub(crate) fn backdrop_opacity(&self) -> f32 {
        if self.full_view.open {
            1.
        } else if self.nav == NavView::Lyrics {
            self.page_opacity()
        } else {
            self.leaving_page_opacity()
        }
    }

    /// The colors to draw at the top, and how visible each is.
    pub(crate) fn page_washes(&self) -> Vec<(Wash, f32)> {
        let to = self.page_wash();
        let from = self.page_change.as_ref().and_then(|change| change.wash);
        // It's already there under the one that fades out, but the lyrics'
        // background is behind it.
        let to_opacity = if self.leaving_lyrics() {
            self.page_opacity()
        } else {
            1.
        };
        let from_opacity = self.leaving_page_opacity();
        to.map(|wash| (wash, to_opacity))
            .into_iter()
            .chain(
                from.filter(|_| from != to && from_opacity > 0.)
                    .map(|wash| (wash, from_opacity)),
            )
            .collect()
    }

    /// The page that was just left, to go under the open one.
    pub(crate) fn render_leaving_page(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let opacity = self.leaving_page_opacity();
        if opacity <= 0. {
            return None;
        }
        // Pages look at which one is open.
        let from = self.page_change.as_ref()?.from.clone();
        let open = std::mem::replace(&mut self.nav, from);
        self.ensure_view_cache();
        let page = self.render_main_view(window, cx);
        self.nav = open;
        Some(
            div()
                .id("leaving-page")
                .absolute()
                .top(px(scaled(TOPBAR_HEIGHT)))
                .bottom_0()
                .left_0()
                .right_0()
                .flex()
                .flex_col()
                .opacity(opacity)
                .child(page)
                .into_any_element(),
        )
    }

    /// The open page, wherever it is on its way in.
    pub(crate) fn render_open_page(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let page = self.render_main_view(window, cx);
        let Some(change) = &self.page_change else {
            return page;
        };
        let rises = self.nav == NavView::Queue;
        let down = if rises {
            (below(change.since.elapsed()) * scaled(RISE_FROM)).round()
        } else {
            0.
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // It would be over the player bar.
            .when(rises, gpui::Styled::overflow_hidden)
            .child(
                div()
                    .relative()
                    .top(px(down))
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .opacity(self.page_opacity())
                    .child(page),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_settles_in_its_place() {
        let at = |ms| below(Duration::from_millis(ms));
        assert_eq!((at(0), at(320), at(5000)), (1., 0., 0.));
        // Most of the way is in the first half.
        assert!(at(160) < 0.1);
        assert_eq!(part(Duration::from_secs(9), ENTER), 1.);
    }
}
