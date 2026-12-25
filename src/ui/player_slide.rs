//! How the full-screen player opens and closes on a phone. It slides up from the
//! small player above the tabs, which fades into it while the tabs go down out of
//! the way, and closes the other way around.

use std::time::{Duration, Instant};

use gpui::{Context, Div, Window, div, prelude::*, px};

use crate::{
    app::{MusicPlayer, state::NavView},
    lyrics::swap::{Entrance, Start},
    ui::page_change::part,
};

/// Of the small player, with its lines at the top.
pub(super) const SMALL_PLAYER_HEIGHT: f32 = 65.;
/// Of the tabs, without what the phone's own bar takes up.
pub(super) const TABS_HEIGHT: f32 = 57.;

const OPENING: Duration = Duration::from_millis(340);
const CLOSING: Duration = Duration::from_millis(280);

pub(crate) struct Slide {
    opening: bool,
    /// How far up it was, from 0 to 1.
    from: f32,
    /// None until it was drawn once, where it starts. That can take a moment, as
    /// the large cover is read for it, and would be missing from the movement.
    since: Option<Instant>,
    drawn: bool,
}

impl Slide {
    pub(crate) fn new(opening: bool, from: f32) -> Self {
        Self {
            opening,
            from,
            since: None,
            drawn: false,
        }
    }

    /// How far up it is, from 0 to 1.
    fn risen(&self, now: Instant) -> f32 {
        let to = if self.opening { 1. } else { 0. };
        let time = if self.opening { OPENING } else { CLOSING };
        let t = self
            .since
            .map_or(0., |since| part(now.duration_since(since), time));
        // Quick at first, then settling.
        to + (self.from - to) * (1. - t).powi(3)
    }

    /// Called before each time it's drawn. Returns whether it's still moving.
    fn step(&mut self, now: Instant) -> bool {
        if std::mem::replace(&mut self.drawn, true) {
            self.since.get_or_insert(now);
        }
        let to = if self.opening { 1. } else { 0. };
        self.since.is_none() || self.risen(now) != to
    }
}

impl MusicPlayer {
    /// How far up the full-screen player is, from 0 to 1.
    pub(crate) fn full_view_risen(&self) -> f32 {
        match &self.full_view.slide {
            Some(slide) => slide.risen(Instant::now()),
            None if self.full_view.open => 1.,
            None => 0.,
        }
    }

    pub(crate) fn step_full_view(&mut self, window: &Window) {
        let compact = self.compact_layout();
        let Some(slide) = &mut self.full_view.slide else {
            return;
        };
        // Once more after it's over, for what's drawn apart from the player.
        window.request_animation_frame();
        if compact && slide.step(Instant::now()) {
            return;
        }
        self.full_view.slide = None;
        if !self.full_view.open && self.nav == NavView::Lyrics {
            self.lyrics_entered = Some(Entrance::Opened(Instant::now(), Start::Waiting));
        }
    }

    /// The full-screen player on its way up or down over the `page`.
    pub(super) fn render_player_slide(
        &self,
        page: Div,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let risen = self.full_view_risen();
        let insets = self.window_insets;
        let whole = px(self.window_height) + insets.top + insets.bottom;
        let tabs = px(TABS_HEIGHT) + insets.bottom;
        let page_height = whole - px(SMALL_PLAYER_HEIGHT) - tabs;
        let dpr = self.scale_factor.max(1.);
        let top = px((f32::from(page_height) * (1. - risen) * dpr).round() / dpr);
        // One is gone before the other can be read.
        let small = (1. - risen / 0.35).max(0.);
        let large = ((risen - 0.15) / 0.55).clamp(0., 1.);
        // The Lyrics page has the same moving background, so that stays put.
        let on_lyrics = self.nav == NavView::Lyrics;

        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(top)
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .h(page_height)
                            .pt(insets.top)
                            .pr(insets.right)
                            .pl(insets.left)
                            .flex()
                            .flex_col()
                            .child(page),
                    ),
            )
            // After the page's own, which it takes the place of.
            .when(on_lyrics, |d| d.child(self.lyrics_bg.place(true)))
            .child(
                div()
                    .absolute()
                    .top(top)
                    .left_0()
                    .w_full()
                    .h(whole)
                    .when(!on_lyrics, |d| d.child(self.lyrics_bg.place(true)))
                    .child(self.render_compact_full_view(window, cx).opacity(large)),
            )
            .when(small > 0., |d| {
                d.child(
                    div()
                        .absolute()
                        .top(top)
                        .left_0()
                        .w_full()
                        .opacity(small)
                        .child(self.render_compact_player_bar(cx)),
                )
            })
            .child(
                div()
                    .absolute()
                    .bottom(-tabs * (risen * 2.).min(1.))
                    .left_0()
                    .w_full()
                    .child(self.render_bottom_nav(cx)),
            )
            // Nothing to press until it's there.
            .child(div().absolute().inset_0().occlude())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_moving_once_it_was_drawn() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut slide = Slide::new(true, 0.);
        assert!(slide.step(at(0)));
        assert_eq!(slide.risen(at(200)), 0.);
        assert!(slide.step(at(200)));
        assert_eq!(slide.risen(at(200)), 0.);
        assert!(slide.risen(at(300)) > 0.5);
        assert!(slide.step(at(500)));
        assert!(!slide.step(at(540)));
        assert_eq!(slide.risen(at(540)), 1.);
    }

    #[test]
    fn it_turns_around_where_it_is() {
        let start = Instant::now();
        let mut slide = Slide::new(false, 0.4);
        slide.step(start);
        slide.step(start);
        assert!((slide.risen(start) - 0.4).abs() < 1e-6);
        assert!(!slide.step(start + CLOSING));
        assert_eq!(slide.risen(start + CLOSING), 0.);
    }
}
