//! How the full-screen player opens and closes on a phone. It slides up from the
//! small player above the tabs, which fades into it while the tabs go down out of
//! the way, and closes the other way around.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{Bounds, Canvas, Context, Div, Pixels, Window, canvas, div, prelude::*, px};

use crate::{
    app::{MusicPlayer, state::NavView},
    lyrics::swap::{Entrance, Start},
    theme::lerp,
    ui::{lyrics_view::keep_cover, page_change::part},
};

/// Of the small player, with its lines at the top.
pub(super) const SMALL_PLAYER_HEIGHT: f32 = 65.;
/// Of the tabs, without what the phone's own bar takes up.
pub(super) const TABS_HEIGHT: f32 = 57.;

const OPENING: Duration = Duration::from_millis(340);
const CLOSING: Duration = Duration::from_millis(280);
const TURNING: Duration = Duration::from_millis(400);

/// Side of the small cover above the lyrics.
pub(super) const SMALL_COVER: f32 = 56.;

/// The sizes an image of the cover is kept in for its way between the large and
/// the small one. Shrinking an image to less than half would make it shimmer.
fn drawn_sides(large: f32) -> [f32; 3] {
    [SMALL_COVER, (SMALL_COVER * large).sqrt(), large]
}

/// Which of these a cover of this `side` is drawn with.
pub(super) fn drawn_side(side: f32, large: f32) -> f32 {
    let mut sides = drawn_sides(large).into_iter();
    // Not quite, as the last step may be a rounding error away.
    sides.find(|drawn| side < drawn + 0.5).unwrap_or(large)
}

pub(crate) struct Slide {
    opening: bool,
    /// How far up it was, from 0 to 1.
    from: f32,
    /// None until it was drawn once, where it starts. That can take a moment, as
    /// the large cover is read for it, and would be missing from the movement.
    since: Option<Instant>,
    drawn: bool,
    /// It's the cover on its way to the lyrics, or back.
    turning: bool,
}

impl Slide {
    pub(crate) fn new(opening: bool, from: f32) -> Self {
        Self {
            opening,
            from,
            since: None,
            drawn: false,
            turning: false,
        }
    }

    fn turning(to_lyrics: bool, from: f32) -> Self {
        Self {
            turning: true,
            ..Self::new(to_lyrics, from)
        }
    }

    /// How far up it is, from 0 to 1.
    fn risen(&self, now: Instant) -> f32 {
        let to = if self.opening { 1. } else { 0. };
        let time = match (self.turning, self.opening) {
            (true, _) => TURNING,
            (false, true) => OPENING,
            (false, false) => CLOSING,
        };
        let mut t = self
            .since
            .map_or(0., |since| part(now.duration_since(since), time));
        if self.turning {
            // The cover is small enough to follow with the eye, so it gets going
            // gently instead of being elsewhere in the next frame.
            t = t.powf(1.6);
        }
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

/// Where the last frame had the large and the small cover, and what they're in.
#[derive(Default)]
pub(crate) struct CoverPlaces {
    pub(super) area: Cell<Bounds<Pixels>>,
    pub(super) large: Cell<Bounds<Pixels>>,
    pub(super) small: Cell<Bounds<Pixels>>,
}

impl CoverPlaces {
    /// The left, top and side of a cover that's `small` of the way from the large
    /// to the small one, as seen from the area.
    pub(super) fn between(&self, small: f32) -> (f32, f32, f32) {
        let area = self.area.get().origin;
        // At either end, the other one may not have been drawn yet.
        let known = |place: Bounds<Pixels>| (place.size.width > px(0.)).then_some(place);
        let large = known(self.large.get()).or(known(self.small.get()));
        let large = large.unwrap_or_default();
        let to = known(self.small.get()).unwrap_or(large);
        let at = |from: Pixels, to: Pixels| lerp(f32::from(from), f32::from(to), small);
        (
            at(large.origin.x - area.x, to.origin.x - area.x),
            at(large.origin.y - area.y, to.origin.y - area.y),
            at(large.size.width, to.size.width),
        )
    }
}

/// Fills its parent and notes where that is.
pub(super) fn note_place(
    places: &Rc<CoverPlaces>,
    which: fn(&CoverPlaces) -> &Cell<Bounds<Pixels>>,
) -> Canvas<()> {
    let places = places.clone();
    canvas(
        move |bounds, _, _| which(&places).set(bounds),
        |_, (), _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl MusicPlayer {
    /// The full-screen player shows the large cover of a song that has lyrics.
    pub(crate) fn lyrics_behind_cover(&self) -> bool {
        let view = &self.full_view;
        self.compact_layout() && view.shown() && !view.lyrics && view.turn.is_none()
    }

    /// How far the full-screen player is from the large cover to the lyrics,
    /// from 0 to 1.
    pub(super) fn turned_to_lyrics(&self) -> f32 {
        match &self.full_view.turn {
            Some(turn) => turn.risen(Instant::now()),
            None if self.full_view.lyrics => 1.,
            None => 0.,
        }
    }

    /// Have the full-screen player on a phone show the lyrics, or the large cover.
    pub(crate) fn turn_to_lyrics(&mut self, lyrics: bool, cx: &mut Context<Self>) {
        let turned = self.turned_to_lyrics();
        self.full_view.turn = Some(Slide::turning(lyrics, turned));
        self.full_view.lyrics = lyrics;
        self.full_view.swipe = None;
        if lyrics {
            self.update_lyric_line();
            self.lyrics_anim.snap_next_frame();
            self.lyrics_entered = Some(Entrance::Opened(Instant::now(), Start::Waiting));
        }
        cx.notify();
    }

    /// Have the cover ready in all sizes it has on its way to the lyrics and back.
    pub(crate) fn keep_turning_cover(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.compact_layout() || !self.full_view.shown() {
            return;
        }
        let large = f32::from(self.full_view.cover_places.large.get().size.width);
        if let Some(shown) = self.shown_song.as_ref().filter(|shown| shown.has_lyrics)
            && large > 0.
        {
            for side in drawn_sides(large) {
                keep_cover(shown, side, window, cx);
            }
        }
    }

    /// Back to the large cover, or else out of full screen.
    pub(crate) fn leave_full_view(&mut self, cx: &mut Context<Self>) {
        if self.compact_layout() && self.full_view.lyrics && self.lyrics().is_some() {
            self.turn_to_lyrics(false, cx);
        } else {
            self.toggle_full_view(cx);
        }
    }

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
        if let Some(turn) = &mut self.full_view.turn {
            window.request_animation_frame();
            if !compact || !turn.step(Instant::now()) {
                self.full_view.turn = None;
            }
        }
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
    fn the_cover_gets_going_gently() {
        let start = Instant::now();
        let mut turn = Slide::turning(true, 0.);
        turn.step(start);
        turn.step(start);
        let at = |ms| turn.risen(start + Duration::from_millis(ms));
        assert!(at(16) < 0.03 && at(200) > 0.6, "{} {}", at(16), at(200));
        // Never a large part of the way in one frame.
        let steps = (0..25).map(|frame| at((frame + 1) * 16) - at(frame * 16));
        assert!(steps.fold(0., f32::max) < 0.09);
        assert_eq!(at(400), 1.);
    }

    #[test]
    fn a_cover_is_never_shrunk_much() {
        let large = 363.;
        for side in 56..=363 {
            let side = side as f32;
            let drawn = drawn_side(side, large);
            assert!(
                drawn + 0.5 > side && drawn < side * 2.6,
                "{side} from {drawn}"
            );
        }
        assert_eq!(drawn_side(SMALL_COVER, large), SMALL_COVER);
        assert_eq!(drawn_side(large + 0.1, large), large);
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
