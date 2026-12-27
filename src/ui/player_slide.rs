//! How the full-screen player opens and closes on a phone. It slides up from the
//! small player above the tabs, which fades into it while the tabs go down out of
//! the way, and closes the other way around. A finger can pull it up as well, and
//! back down.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    Bounds, Canvas, Context, Div, Pixels, Point, ScrollEvent, ScrollSource, TouchPhase, Window,
    canvas, div, prelude::*, px, rgb,
};

use crate::{
    app::{
        MusicPlayer,
        state::{NavView, SliderKind},
    },
    lyrics::swap::{Entrance, Start},
    theme::{BG, lerp},
    ui::{
        cover_swipe::{FLICK, FLICK_AT_LEAST, FingerSpeed, TAP},
        lyrics_view::keep_cover,
        menu_sheet::goes_down,
        page_change::part,
    },
};

/// Of the small player, with its lines at the top.
pub(super) const SMALL_PLAYER_HEIGHT: f32 = 65.;
/// Of the tabs, without what the phone's own bar takes up.
pub(super) const TABS_HEIGHT: f32 = 57.;

const OPENING: Duration = Duration::from_millis(340);
const CLOSING: Duration = Duration::from_millis(280);
const TURNING: Duration = Duration::from_millis(400);
/// However quickly it was flicked.
const SHORTEST: Duration = Duration::from_millis(140);

/// How far up it has to be pulled to go on opening.
const FAR_ENOUGH: f32 = 0.35;
/// How far down, to go on closing.
const FAR_DOWN: f32 = 0.2;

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
    time: Duration,
    /// A finger has it, so it stays where it is.
    held: bool,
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
            time: if opening { OPENING } else { CLOSING },
            held: false,
            turning: false,
        }
    }

    fn turning(to_lyrics: bool, from: f32) -> Self {
        Self {
            turning: true,
            time: TURNING,
            ..Self::new(to_lyrics, from)
        }
    }

    /// Where a finger has it.
    pub(crate) fn held_at(risen: f32) -> Self {
        Self {
            held: true,
            ..Self::new(true, risen)
        }
    }

    /// Goes on by itself, as quickly as the finger let go of it. `speed` is
    /// upwards, in ways per second.
    pub(super) fn let_go(&self, opening: bool, speed: f32, now: Instant) -> Self {
        let mut slide = Self::new(opening, self.from);
        let (left, speed) = if opening {
            (1. - self.from, speed)
        } else {
            (self.from, -speed)
        };
        if speed > 0. {
            // It starts with three times its average speed: see `risen`.
            let time = Duration::from_secs_f32((3. * left / speed).min(1.));
            slide.time = time.clamp(SHORTEST, slide.time);
        }
        slide.drawn = self.drawn;
        slide.since = self.drawn.then_some(now);
        slide
    }

    /// How far up it is, from 0 to 1.
    pub(super) fn risen(&self, now: Instant) -> f32 {
        if self.held {
            return self.from;
        }
        let to = if self.opening { 1. } else { 0. };
        let mut t = self
            .since
            .map_or(0., |since| part(now.duration_since(since), self.time));
        if self.turning {
            // The cover is small enough to follow with the eye, so it gets going
            // gently instead of being elsewhere in the next frame.
            t = t.powf(1.6);
        }
        // Quick at first, then settling.
        to + (self.from - to) * (1. - t).powi(3)
    }

    /// Called before each time it's drawn. Returns whether it's still moving.
    pub(super) fn step(&mut self, now: Instant) -> bool {
        if std::mem::replace(&mut self.drawn, true) && !self.held {
            self.since.get_or_insert(now);
        }
        let to = if self.opening { 1. } else { 0. };
        self.since.is_none() || self.risen(now) != to
    }
}

/// What a tap on part of the small player does.
type Tap = fn(&mut MusicPlayer, &mut Context<MusicPlayer>);

/// A finger on the small player, or one that pulls the full-screen one down.
pub(crate) struct Pull {
    start: Point<Pixels>,
    /// Where it is now.
    at: Point<Pixels>,
    /// How far up the player was at the start: 0 or 1.
    from: f32,
    /// It would scroll something, if that could be scrolled.
    panning: bool,
    /// Upwards.
    speed: FingerSpeed,
    tapping: bool,
    /// None opens the full-screen player.
    tap: Option<Tap>,
}

/// Whether a player that's let go of here goes on opening. `pulled` is how many
/// pixels up it is, and `speed` how many it moves up in a second.
fn goes_up(risen: f32, pulled: f32, speed: f32) -> bool {
    if speed.abs() >= FLICK && pulled >= FLICK_AT_LEAST {
        speed > 0.
    } else {
        risen >= FAR_ENOUGH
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
        // Held sideways, they're beside each other.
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
        if let Some(shown) = &self.shown_song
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

    /// It was left while held sideways, and is still there until the phone's
    /// screen has turned upright.
    pub(crate) fn turning_back(&self) -> bool {
        let view = &self.full_view;
        !view.open && view.slide.as_ref().is_some_and(|slide| slide.held)
    }

    pub(crate) fn step_full_view(&mut self, window: &Window) {
        let (compact, phone) = (self.compact_layout(), self.phone_player());
        if self.turning_back() && !self.sideways_phone() {
            self.full_view.slide = None;
        }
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
        if !slide.held {
            window.request_animation_frame();
        }
        if phone && slide.step(Instant::now()) {
            return;
        }
        self.full_view.slide = None;
        if !self.full_view.open && self.nav == NavView::Lyrics {
            self.lyrics_entered = Some(Entrance::Opened(Instant::now(), Start::Waiting));
        }
    }

    /// How far up the small player goes to become the full-screen one, which is
    /// the height of the page above it. Held sideways, that's all of the screen.
    fn slide_height(&self) -> Pixels {
        let insets = self.window_insets;
        if self.sideways_phone() {
            return px(self.window_height) + insets.top + insets.bottom;
        }
        px(self.window_height - SMALL_PLAYER_HEIGHT - TABS_HEIGHT) + insets.top
    }

    /// A finger is on the small player. The full-screen one is there from then on,
    /// so that its cover is ready once it moves.
    pub(super) fn grab_player(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.grab_player_at(at, None, cx);
    }

    /// The same for its buttons, which do this if they're only tapped.
    pub(super) fn grab_player_button(
        &mut self,
        at: Point<Pixels>,
        tap: Tap,
        cx: &mut Context<Self>,
    ) {
        self.grab_player_at(at, Some(tap), cx);
    }

    fn grab_player_at(&mut self, at: Point<Pixels>, tap: Option<Tap>, cx: &mut Context<Self>) {
        if self.dragging.is_some() || self.full_view.shown() {
            return;
        }
        if tap.is_none() {
            self.hold_player(cx);
        }
        self.full_view.pull = Some(Pull {
            start: at,
            at,
            from: 0.,
            panning: false,
            speed: FingerSpeed::new(-f32::from(at.y), Instant::now()),
            tapping: true,
            tap,
        });
        self.dragging = Some(SliderKind::Player);
    }

    /// Open the full-screen player for a finger to move, all the way down.
    fn hold_player(&mut self, cx: &mut Context<Self>) {
        self.toggle_full_view(cx);
        self.full_view.slide = Some(Slide::held_at(0.));
    }

    /// A finger on the full-screen player goes down, which takes the player along.
    fn hold_open_player(&mut self, at: Point<Pixels>, panning: bool, cx: &mut Context<Self>) {
        self.full_view.slide = Some(Slide::held_at(1.));
        self.full_view.pull = Some(Pull {
            start: at,
            at,
            from: 1.,
            panning,
            speed: FingerSpeed::new(-f32::from(at.y), Instant::now()),
            tapping: false,
            tap: None,
        });
        cx.notify();
    }

    /// The finger on the large cover goes down rather than sideways.
    pub(super) fn pull_down_by_cover(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.let_go_of_cover();
        self.hold_open_player(at, false, cx);
        self.dragging = Some(SliderKind::Player);
    }

    /// Whether a finger put down here can pull the full-screen player down. On the
    /// lyrics, it scrolls those.
    fn can_pull_down(&self, at: Point<Pixels>) -> bool {
        let view = &self.full_view;
        // Held sideways, they're there all the time.
        let on_lyrics = (view.lyrics || self.sideways_phone())
            && self.lyrics().is_some()
            && self.lyrics_smooth.handle.bounds().contains(&at);
        self.phone_player()
            && view.open
            && view.slide.is_none()
            && view.turn.is_none()
            && self.dragging.is_none()
            && self.context_menu.is_none()
            && self.menu_sheet.is_none()
            && !self.show_settings
            && !self.dialog_open()
            && !on_lyrics
    }

    /// A finger moves over the window. Returns whether that pulls the full-screen
    /// player down, and so does nothing else.
    pub(super) fn pan_player(&mut self, ev: &ScrollEvent, cx: &mut Context<Self>) -> bool {
        if ev.source != ScrollSource::Touch {
            return false;
        }
        if ev.touch_phase == TouchPhase::Started {
            self.full_view.may_pull_down = self.can_pull_down(ev.position);
        }
        let by = ev.delta.pixel_delta(px(20.));
        let pulling = self.full_view.pull.as_ref().is_some_and(|p| p.panning);
        if !pulling {
            if !self.full_view.may_pull_down {
                return false;
            }
            let lifted = matches!(ev.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled);
            if lifted || by.y <= px(0.) {
                // It may not have moved yet.
                self.full_view.may_pull_down = !lifted && by.x == px(0.) && by.y == px(0.);
                return false;
            }
            self.full_view.may_pull_down = false;
            self.hold_open_player(ev.position, true, cx);
        }
        match ev.touch_phase {
            TouchPhase::Started | TouchPhase::Moved => {
                if let Some(mut at) = self.full_view.pull.as_ref().map(|pull| pull.at) {
                    at.y += by.y;
                    self.pull_player(at, cx);
                }
            }
            TouchPhase::Ended => self.drop_player(cx),
            TouchPhase::Cancelled => self.stop_pulling(cx),
        }
        true
    }

    pub(crate) fn pull_player(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        // Something else may have closed it.
        let Some(mut pull) = self.full_view.pull.take() else {
            return;
        };
        let up = f32::from(pull.start.y - at.y);
        pull.tapping &= up.hypot(f32::from(at.x - pull.start.x)) < TAP;
        pull.speed.moved_to(-f32::from(at.y), Instant::now());
        if !pull.tapping && up > 0. && !self.full_view.shown() {
            self.hold_player(cx);
        }
        pull.at = at;
        let from = pull.from;
        self.full_view.pull = Some(pull);
        let height = f32::from(self.slide_height()).max(1.);
        if let Some(slide) = self.full_view.slide.as_mut().filter(|slide| slide.held) {
            slide.from = (from + up / height).clamp(0., 1.);
            cx.notify();
        }
    }

    /// The finger was lifted.
    pub(crate) fn drop_player(&mut self, cx: &mut Context<Self>) {
        let Some(pull) = self.full_view.pull.take() else {
            return;
        };
        if let Some(tap) = pull.tap.filter(|_| pull.tapping) {
            tap(self, cx);
            return;
        }
        let speed = pull.speed.at_release(Instant::now());
        self.let_go_of_held(&pull, speed, cx);
    }

    /// Stop moving the player, which goes back to where it was.
    pub(crate) fn let_go_of_player(&mut self, cx: &mut Context<Self>) {
        if self.dragging == Some(SliderKind::Player) {
            self.dragging = None;
            self.stop_pulling(cx);
        }
    }

    fn stop_pulling(&mut self, cx: &mut Context<Self>) {
        if let Some(mut pull) = self.full_view.pull.take() {
            pull.tapping = false;
            let back = if pull.from > 0. { FLICK } else { -FLICK };
            self.let_go_of_held(&pull, back, cx);
        }
    }

    fn let_go_of_held(&mut self, pull: &Pull, speed: f32, cx: &mut Context<Self>) {
        let Some(held) = self.full_view.slide.take_if(|slide| slide.held) else {
            return;
        };
        let height = f32::from(self.slide_height()).max(1.);
        let opens = if pull.from > 0. {
            !goes_down(height * (1. - held.from), height * FAR_DOWN, -speed)
        } else {
            pull.tapping || goes_up(held.from, held.from * height, speed)
        };
        let next = if !opens && self.sideways_phone() {
            Some(held)
        } else if pull.tapping {
            Some(Slide::new(true, held.from))
        } else {
            // It's down already if it never moved. The next touch can be there right
            // away: after a scroll, Android's touches come with a cancelled one first.
            let moves = opens || held.from > 0.;
            moves.then(|| held.let_go(opens, speed / height, Instant::now()))
        };
        if !opens {
            self.toggle_full_view(cx);
        }
        self.full_view.slide = next;
        cx.notify();
    }

    /// The full-screen player of a phone held sideways, while a finger pulls it down
    /// or the screen is about to turn. There's no page to see until it has.
    pub(super) fn render_sideways_slide(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let whole = self.slide_height();
        let dpr = self.scale_factor.max(1.);
        let top = f32::from(whole) * (1. - self.full_view_risen());
        let top = px((top * dpr).round() / dpr);
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            // The moving background is under all of it.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .w_full()
                    .h(top)
                    .bg(rgb(BG)),
            )
            .child(
                div()
                    .absolute()
                    .top(top)
                    .left_0()
                    .w_full()
                    .h(whole)
                    .child(self.render_full_view(window, cx)),
            )
            // Nothing to press on the way.
            .child(div().absolute().inset_0().occlude())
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
        let page_height = self.slide_height();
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
    fn it_stays_where_a_finger_holds_it() {
        let start = Instant::now();
        let mut slide = Slide::held_at(0.);
        slide.from = 0.4;
        for ms in [0, 16, 5000] {
            let now = start + Duration::from_millis(ms);
            assert!(slide.step(now));
            assert_eq!(slide.risen(now), 0.4);
        }
        // From there it goes on at once, and no slower than the finger did.
        let gone = |speed| slide.let_go(true, speed, start);
        let next = start + Duration::from_millis(16);
        assert!((gone(0.).risen(start) - 0.4).abs() < 1e-6);
        assert!(gone(0.).risen(next) > 0.4);
        assert!(gone(6.).risen(next) > 0.4 + 6. * 0.016 * 0.9);
        assert_eq!(gone(100.).time, SHORTEST);
        assert_eq!(slide.let_go(false, 0., start).risen(start + CLOSING), 0.);
    }

    #[test]
    fn it_opens_when_pulled_far_or_quickly() {
        assert!(goes_up(0.5, 350., 0.) && !goes_up(0.2, 140., 0.));
        assert!(goes_up(0.1, 70., 900.) && !goes_up(0.01, 7., 900.));
        // Flicked back down, however far up it was.
        assert!(!goes_up(0.8, 560., -900.));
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
