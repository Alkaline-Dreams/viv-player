//! The covers of the full-screen player on a phone, which are next to each other:
//! another song's slides in from the side it's on, and dragging the cover far
//! enough skips to that song. Dragging it down closes the player.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{Context, Div, Image, Pixels, Point, Window, div, prelude::*, px};

use crate::{
    app::{
        MusicPlayer, ShownSong,
        state::{SliderKind, Track},
    },
    tags::metadata,
    theme::lerp,
    ui::{
        decoded_images::prepare_large_art,
        lyrics_view::{cover_square, stretched_cover},
        page_change::part,
    },
};

const TIME: Duration = Duration::from_millis(340);
/// Longest to wait for the next song once its cover is there.
const LONGEST_WAIT: Duration = Duration::from_secs(1);

/// Between two covers.
const GAP: f32 = 24.;
/// Size of a cover that's one place away from the middle, where it's 1.
const AWAY: f32 = 0.82;
/// A finger that moves less only tapped.
pub(super) const TAP: f32 = 8.;
/// How much of its size a cover has to be dragged to skip.
const FAR_ENOUGH: f32 = 0.3;
/// Or how quickly, in pixels per second, and at least this far.
pub(super) const FLICK: f32 = 450.;
pub(super) const FLICK_AT_LEAST: f32 = 16.;
/// A finger that rested this long before it let go didn't flick.
const REST: Duration = Duration::from_millis(80);
/// How far the cover follows the finger if there's no song on that side.
const HELD_BACK: f32 = 0.25;

/// Which of the songs beside the playing one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Previous,
    Next,
}

impl Side {
    /// Where its cover is, in places to the right.
    fn place(self) -> f32 {
        match self {
            Side::Previous => -1.,
            Side::Next => 1.,
        }
    }

    /// The one that shows with the cover `offset` pixels to the right.
    fn shown_at(offset: f32) -> Option<Self> {
        if offset < 0. {
            Some(Side::Next)
        } else {
            (offset > 0.).then_some(Side::Previous)
        }
    }
}

/// From the middle of one cover `side` pixels large to that of the next: at least
/// so far that only one shows. As one shrinks just as much as the other grows,
/// there's the same gap between them all the way.
fn pitch(side: f32, view: f32) -> f32 {
    (side * (1. + AWAY) / 2. + GAP).max((view + side * AWAY) / 2.)
}

/// The size of a cover this far from the middle.
fn size_at(distance: f32, pitch: f32) -> f32 {
    lerp(1., AWAY, (distance.abs() / pitch.max(1.)).min(1.))
}

/// Where a cover that's let go of should go, if not back.
fn skip_to(offset: f32, speed: f32, cover_side: f32) -> Option<Side> {
    let side = Side::shown_at(offset)?;
    let flicked = offset.abs() >= FLICK_AT_LEAST && speed.abs() >= FLICK;
    if flicked {
        // Flicking it back means staying.
        return (speed.signum() == offset.signum()).then_some(side);
    }
    (offset.abs() >= cover_side * FAR_ENOUGH).then_some(side)
}

/// How quickly a finger moves in one direction, in pixels per second.
pub(super) struct FingerSpeed {
    last: (Instant, f32),
    speed: f32,
}

impl FingerSpeed {
    pub(super) fn new(at: f32, now: Instant) -> Self {
        Self {
            last: (now, at),
            speed: 0.,
        }
    }

    pub(super) fn moved_to(&mut self, at: f32, now: Instant) {
        let passed = now.duration_since(self.last.0).as_secs_f32();
        if passed > 0. {
            let speed = (at - self.last.1) / passed;
            // How it moved before a rest says nothing about how it moves now.
            let before = self.at_release(now);
            self.speed = (before + speed) * 0.5;
            self.last = (now, at);
        }
    }

    /// As it's lifted.
    pub(super) fn at_release(&self, now: Instant) -> f32 {
        if now.duration_since(self.last.0) < REST {
            self.speed
        } else {
            0.
        }
    }
}

struct Finger {
    start: Point<Pixels>,
    /// Where the cover was then.
    offset: f32,
    /// To the right.
    speed: FingerSpeed,
    tapping: bool,
}

/// The covers on their way sideways. Offsets are how many pixels the shown song's
/// cover is to the right of its place.
pub(crate) struct CoverSwipe {
    from: f32,
    to: f32,
    /// None until it was drawn once, as drawing a new cover can take a moment.
    since: Option<Instant>,
    drawn: bool,
    finger: Option<Finger>,
    /// Skipping to this side, but its song isn't the shown one yet.
    coming: Option<(Side, Option<ShownSong>)>,
    /// The song before the shown one, and where its cover is.
    leaving: Option<(Side, ShownSong)>,
}

impl CoverSwipe {
    fn new(from: f32, to: f32) -> Self {
        Self {
            from,
            to,
            since: None,
            drawn: false,
            finger: None,
            coming: None,
            leaving: None,
        }
    }

    fn offset(&self, now: Instant) -> f32 {
        let t = self
            .since
            .map_or(0., |since| part(now.duration_since(since), TIME));
        // Quick at first, then settling.
        self.to + (self.from - self.to) * (1. - t).powi(3)
    }

    /// Called before each time it's drawn. Returns whether it's still needed.
    fn step(&mut self, now: Instant) -> bool {
        if self.finger.is_some() {
            return true;
        }
        if std::mem::replace(&mut self.drawn, true) {
            self.since.get_or_insert(now);
        }
        let Some(since) = self.since else {
            return true;
        };
        let elapsed = now.duration_since(since);
        if self.coming.is_none() {
            return elapsed < TIME;
        }
        if elapsed > LONGEST_WAIT {
            *self = Self::new(self.offset(now), 0.);
        }
        true
    }

    /// The song on this `side` is the shown one from now on, so the offset is that
    /// of its cover. `pitch` is from one cover to the next.
    fn arrive(&mut self, side: Side, old: ShownSong, pitch: f32, now: Instant) {
        let shift = side.place() * pitch;
        if self.coming.take_if(|(to, _)| *to == side).is_some() {
            self.from += shift;
            self.to += shift;
        } else {
            *self = Self::new(self.offset(now) + shift, 0.);
        }
        let back = match side {
            Side::Previous => Side::Next,
            Side::Next => Side::Previous,
        };
        self.leaving = Some((back, old));
    }
}

/// A song beside the playing one, whose cover is kept ready.
pub(crate) struct Beside {
    side: Side,
    song: ShownSong,
}

impl MusicPlayer {
    /// The full-screen player's cover, on a phone.
    fn swipe_side(&self) -> f32 {
        f32::from(self.full_view.cover_places.large.get().size.width)
    }

    fn swipe_pitch(&self) -> f32 {
        pitch(self.swipe_side(), self.window_width)
    }

    /// The full-screen player on a phone would show this song's cover, not its
    /// lyrics.
    fn large_cover_of(&self, song: &ShownSong) -> bool {
        self.compact_layout()
            && self.full_view.open
            && self.full_view.turn.is_none()
            && !(self.full_view.lyrics && song.has_lyrics)
    }

    fn song_beside(&self, side: Side) -> Option<&Track> {
        match side {
            Side::Previous => self.history.back()?.first(),
            Side::Next => self.tracks.get(self.next_index()?),
        }
    }

    fn can_skip_to(&self, side: Side) -> bool {
        match side {
            Side::Previous => !self.history.is_empty(),
            Side::Next => self.has_next(),
        }
    }

    /// The shown song just changed from `old`: bring in its cover.
    pub(super) fn cover_changed(&mut self, old: ShownSong) {
        let slides = self.full_view.slide.is_none()
            && self.large_cover_of(&old)
            && self
                .shown_song
                .as_ref()
                .is_some_and(|new| self.large_cover_of(new));
        self.let_go_of_cover();
        if !slides {
            self.full_view.swipe = None;
            return;
        }
        let side = if self.full_view.went_back {
            Side::Previous
        } else {
            Side::Next
        };
        let pitch = self.swipe_pitch();
        self.full_view
            .swipe
            .get_or_insert_with(|| CoverSwipe::new(0., 0.))
            .arrive(side, old, pitch, Instant::now());
    }

    pub(crate) fn step_cover_swipe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.shown_song.as_ref();
        if !shown.is_some_and(|song| self.large_cover_of(song)) {
            self.let_go_of_cover();
            self.full_view.swipe = None;
            self.full_view.beside.clear();
            return;
        }
        if let Some(swipe) = &mut self.full_view.swipe {
            let held = swipe.finger.is_some();
            if !swipe.step(Instant::now()) {
                self.full_view.swipe = None;
            } else if !held {
                window.request_animation_frame();
            }
        }
        // The playing song goes first.
        if self.meta.is_some() {
            self.keep_covers_beside(cx);
        }
        for beside in &self.full_view.beside {
            if let Some(cover) = &beside.song.cover {
                prepare_large_art(cover, window, cx);
            }
        }
    }

    /// Have the large covers of the previous and next song ready.
    fn keep_covers_beside(&mut self, cx: &mut Context<Self>) {
        for side in [Side::Previous, Side::Next] {
            let mut track = self.song_beside(side).cloned();
            if track.is_none() && side == Side::Next {
                track = self.starts_over_with().cloned();
            }
            let known = self.full_view.beside.iter().position(|b| b.side == side);
            if let Some(known) = known {
                let id = self.full_view.beside[known].song.track.id;
                if track.as_ref().is_some_and(|track| track.id == id) {
                    continue;
                }
                self.full_view.beside.remove(known);
            }
            let Some(track) = track else {
                continue;
            };
            let (id, path) = (track.id, track.path.clone());
            let small = track.thumb.clone();
            self.full_view.beside.push(Beside {
                side,
                song: ShownSong::new(track, small, true),
            });
            let read = cx
                .background_executor()
                .spawn(async move { metadata::read_large_cover(&path) });
            cx.spawn(async move |this, cx| {
                let cover: Option<Arc<Image>> = read.await;
                this.update(cx, |this, cx| {
                    let beside = &mut this.full_view.beside;
                    let beside = beside
                        .iter_mut()
                        .find(|b| b.side == side && b.song.track.id == id);
                    if let (Some(beside), Some(cover)) = (beside, cover) {
                        beside.song = ShownSong::new(beside.song.track.clone(), Some(cover), true);
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn cover_beside(&self, side: Side) -> Option<&ShownSong> {
        let mut beside = self.full_view.beside.iter();
        beside.find(|b| b.side == side).map(|b| &b.song)
    }

    pub(super) fn grab_cover(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let now = Instant::now();
        let swipe = self.full_view.swipe.as_ref();
        if swipe.is_some_and(|swipe| swipe.coming.is_some()) || self.dragging.is_some() {
            return;
        }
        let offset = swipe.map_or(0., |swipe| swipe.offset(now));
        let mut swipe = CoverSwipe::new(offset, 0.);
        swipe.finger = Some(Finger {
            start: at,
            offset,
            speed: FingerSpeed::new(f32::from(at.x), now),
            tapping: true,
        });
        self.full_view.swipe = Some(swipe);
        self.dragging = Some(SliderKind::Cover);
        cx.notify();
    }

    pub(crate) fn drag_cover(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let ways = [Side::Previous, Side::Next].map(|side| (side, self.can_skip_to(side)));
        let Some(swipe) = &mut self.full_view.swipe else {
            return;
        };
        let Some(finger) = &mut swipe.finger else {
            return;
        };
        let (moved, down) = (
            f32::from(at.x - finger.start.x),
            f32::from(at.y - finger.start.y),
        );
        let was_tapping = finger.tapping;
        finger.tapping &= moved.hypot(down) < TAP;
        if was_tapping && !finger.tapping && down > moved.abs() && finger.offset == 0. {
            self.pull_down_by_cover(at, cx);
            return;
        }
        finger.speed.moved_to(f32::from(at.x), Instant::now());
        let offset = finger.offset + moved;
        let free = Side::shown_at(offset).is_none_or(|side| ways.contains(&(side, true)));
        swipe.from = if free { offset } else { offset * HELD_BACK };
        cx.notify();
    }

    /// The finger was lifted: skip to another song, go back, or open the lyrics if
    /// it was only a tap.
    pub(crate) fn drop_cover(&mut self, cx: &mut Context<Self>) {
        let Some(swipe) = &mut self.full_view.swipe else {
            return;
        };
        let Some(finger) = swipe.finger.take() else {
            return;
        };
        let offset = swipe.from;
        if finger.tapping {
            if self.lyrics().is_some() {
                self.turn_to_lyrics(true, cx);
            }
            return;
        }
        let speed = finger.speed.at_release(Instant::now());
        let Some(side) =
            skip_to(offset, speed, self.swipe_side()).filter(|side| self.can_skip_to(*side))
        else {
            return;
        };
        let mut swipe = CoverSwipe::new(offset, -side.place() * self.swipe_pitch());
        let beside = &mut self.full_view.beside;
        let song = beside.iter().position(|b| b.side == side);
        swipe.coming = Some((side, song.map(|ix| beside.remove(ix).song)));
        self.full_view.swipe = Some(swipe);
        match side {
            Side::Previous => self.play_previous(cx),
            Side::Next => self.next(cx),
        }
    }

    /// Stop dragging the cover, without skipping.
    pub(crate) fn let_go_of_cover(&mut self) {
        if self.dragging != Some(SliderKind::Cover) {
            return;
        }
        self.dragging = None;
        if let Some(swipe) = &mut self.full_view.swipe {
            swipe.finger = None;
        }
    }

    /// The shown song's cover, and the one beside it that can be seen, if any.
    pub(super) fn render_cover_strip(&self, shown: &ShownSong, side: f32) -> Div {
        let strip = div().absolute().top_0().left_0().size_full();
        let Some(swipe) = &self.full_view.swipe else {
            return strip.child(cover_square(shown, side));
        };
        let offset = swipe.offset(Instant::now());
        let pitch = self.swipe_pitch();
        let dpr = self.scale_factor.max(1.);
        let cover = |song: &ShownSong, place: f32| {
            let from_middle = offset + place * pitch;
            let size = side * size_at(from_middle, pitch);
            let inset = (side - size) / 2.;
            let on_pixels = |v: f32| (v * dpr).round() / dpr;
            div()
                .absolute()
                .top(px(on_pixels(inset)))
                .left(px(on_pixels(from_middle + inset)))
                .child(stretched_cover(song, size, side))
        };
        let beside = match (&swipe.coming, &swipe.leaving) {
            (Some((at, song)), _) => song.as_ref().map(|song| (*at, song)),
            (None, Some((at, song))) => Some((*at, song)),
            (None, None) => {
                Side::shown_at(offset).and_then(|at| Some((at, self.cover_beside(at)?)))
            }
        };
        strip
            .children(beside.map(|(at, song)| cover(song, at.place())))
            .child(cover(shown, 0.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: u64) -> ShownSong {
        ShownSong::new(Track::new(id, "song.mp3".into()), None, false)
    }

    #[test]
    fn a_finger_that_rested_forgets_its_speed() {
        let start = Instant::now();
        let mut finger = FingerSpeed::new(0., start);
        for step in 1..=5u8 {
            let now = start + Duration::from_millis(16) * u32::from(step);
            finger.moved_to(f32::from(step) * 32., now);
        }
        let moved = start + Duration::from_millis(80);
        assert!(finger.at_release(moved) > 1500.);
        assert_eq!(finger.at_release(moved + REST), 0.);
        // A twitch as it's lifted isn't a flick.
        let lifted = moved + Duration::from_millis(400);
        finger.moved_to(162., lifted);
        assert!(finger.at_release(lifted) < 10.);
    }

    #[test]
    fn it_skips_when_dragged_far_or_quickly() {
        assert_eq!(skip_to(-150., 0., 360.), Some(Side::Next));
        assert_eq!(skip_to(150., 0., 360.), Some(Side::Previous));
        assert_eq!(skip_to(-60., 0., 360.), None);
        assert_eq!(skip_to(-60., -900., 360.), Some(Side::Next));
        // Flicked back, however far it was.
        assert_eq!(skip_to(-200., 900., 360.), None);
        assert_eq!(skip_to(-5., -900., 360.), None);
        assert_eq!(skip_to(0., 0., 360.), None);
    }

    #[test]
    fn covers_grow_towards_the_middle_with_the_same_gap() {
        let (side, view) = (360., 408.);
        let pitch = pitch(side, view);
        assert_eq!(size_at(0., pitch), 1.);
        assert_eq!(size_at(-pitch, pitch), AWAY);
        for part in [0.1, 0.5, 0.9] {
            let (left, right) = (-pitch * part, pitch * (1. - part));
            let halves = side * (size_at(left, pitch) + size_at(right, pitch)) / 2.;
            assert!((right - left - halves - GAP).abs() < 0.01);
        }
        // The next one is just out of view.
        assert!(pitch - side * AWAY / 2. >= view / 2. - 0.01);
    }

    #[test]
    fn covers_stay_where_they_are_as_the_song_changes() {
        let start = Instant::now();
        let mut swipe = CoverSwipe::new(-120., -400.);
        swipe.coming = Some((Side::Next, Some(song(2))));
        swipe.step(start);
        swipe.step(start);
        let now = start + TIME / 4;
        let coming = swipe.offset(now) + 400.;
        swipe.arrive(Side::Next, song(1), 400., now);
        assert!((swipe.offset(now) - coming).abs() < 0.01);
        assert!(
            swipe
                .leaving
                .as_ref()
                .is_some_and(|l| l.0 == Side::Previous)
        );
        assert!(!swipe.step(start + TIME));
        assert_eq!(swipe.offset(start + TIME), 0.);
    }

    #[test]
    fn a_song_that_changes_by_itself_slides_in() {
        let now = Instant::now();
        let mut swipe = CoverSwipe::new(0., 0.);
        swipe.arrive(Side::Previous, song(1), 400., now);
        assert_eq!(swipe.offset(now), -400.);
        assert!(swipe.step(now) && swipe.step(now));
        assert!(!swipe.step(now + TIME));
    }

    #[test]
    fn it_goes_back_if_the_song_never_comes() {
        let start = Instant::now();
        let mut swipe = CoverSwipe::new(-200., -400.);
        swipe.coming = Some((Side::Next, None));
        swipe.step(start);
        swipe.step(start);
        assert!(swipe.step(start + TIME));
        let late = start + LONGEST_WAIT + TIME;
        assert!(swipe.step(late));
        assert!(swipe.coming.is_none());
        assert_eq!((swipe.from, swipe.to), (-400., 0.));
    }
}
